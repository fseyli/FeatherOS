//! Feather Pulse — bounded SQLite telemetry history + hourly downsampling,
//! unified event timeline, real power/UPS readings, and notification channels
//! with quiet hours (M6).

use std::{net::SocketAddr, time::Duration};

use axum::{
    Json,
    extract::{ConnectInfo, Path, Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use feather_core::{power_sensors::PowerSensorReport, protocol::Op};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::SqlitePool;

use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    state::AppState,
    sys,
};

/// 1-minute sample retention (48 hours = max 2,880 rows).
const SAMPLE_RETENTION_SECS: i64 = 48 * 3600;
/// 1-hour rollup retention (90 days = max 2,160 rows).
const HOURLY_RETENTION_SECS: i64 = 90 * 86_400;

// ---------------------------------------------------------------------------
// Background recorder & bounded downsampler
// ---------------------------------------------------------------------------

pub fn spawn_recorder(state: AppState) {
    tokio::spawn(async move {
        // Wait briefly for the first telemetry snapshot, then record immediately so charts have data.
        tokio::time::sleep(Duration::from_secs(2)).await;
        loop {
            if let Err(err) = record_tick(&state).await {
                tracing::debug!(error = %err, "pulse history tick skipped");
            }
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    });
}

async fn record_tick(state: &AppState) -> anyhow::Result<()> {
    let snap = state.telemetry.borrow().clone();
    let now = db::now();
    let mem_pct = if snap.memory.total > 0 {
        (snap.memory.used as f64 / snap.memory.total as f64) * 100.0
    } else {
        0.0
    };
    let power_watts = probe_power_quiet().await.and_then(|p| if p.measured { p.watts } else { None });

    sqlx::query(
        "INSERT OR REPLACE INTO metrics_samples (ts, cpu_pct, mem_pct, temp_c, rx_bps, tx_bps, load_1, power_watts)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(now)
    .bind(f64::from(snap.cpu.usage))
    .bind(mem_pct)
    .bind(snap.cpu.temperature.map(f64::from))
    .bind(snap.network.rx_bps as i64)
    .bind(snap.network.tx_bps as i64)
    .bind(snap.load[0])
    .bind(power_watts)
    .execute(&state.db)
    .await?;

    // Roll up the current hour bucket in place so 7D/30D queries stay fast and bounded.
    let hour_ts = now - (now % 3600);
    let mut volume_tx = state.db.begin().await?;
    for volume in &snap.disks {
        sqlx::query("INSERT OR REPLACE INTO volume_history(mount,device,hour,ts,capacity,free) VALUES(?,?,?,?,?,?)")
            .bind(&volume.mount_point).bind(&volume.name).bind(hour_ts).bind(now)
            .bind(volume.total as i64).bind(volume.available as i64).execute(&mut *volume_tx).await?;
    }
    sqlx::query("DELETE FROM volume_history WHERE ts < ?").bind(now-HOURLY_RETENTION_SECS).execute(&mut *volume_tx).await?;
    volume_tx.commit().await?;
    let hour_end = hour_ts + 3600;
    sqlx::query(
        "INSERT OR REPLACE INTO metrics_hourly
            (ts, cpu_avg, cpu_max, mem_avg, mem_max, temp_max, rx_bps_avg, tx_bps_avg, power_avg, sample_count)
         SELECT ?,
                AVG(cpu_pct), MAX(cpu_pct),
                AVG(mem_pct), MAX(mem_pct),
                MAX(temp_c),
                CAST(AVG(rx_bps) AS INTEGER),
                CAST(AVG(tx_bps) AS INTEGER),
                AVG(power_watts),
                COUNT(*)
         FROM metrics_samples WHERE ts >= ? AND ts < ?",
    )
    .bind(hour_ts)
    .bind(hour_ts)
    .bind(hour_end)
    .execute(&state.db)
    .await?;

    // Enforce bounded storage.
    let _ = sqlx::query("DELETE FROM metrics_samples WHERE ts < ?")
        .bind(now - SAMPLE_RETENTION_SECS)
        .execute(&state.db)
        .await;
    let _ = sqlx::query("DELETE FROM metrics_hourly WHERE ts < ?")
        .bind(now - HOURLY_RETENTION_SECS)
        .execute(&state.db)
        .await;

    // Lightweight live threshold events (deduplicated per hour).
    if let Some(t) = snap.cpu.temperature
        && t >= 90.0
    {
        emit_event(
            state,
            "critical",
            "thermal",
            "High CPU temperature",
            Some(&format!("CPU package reached {t:.1}°C")),
            3600,
        )
        .await;
    }
    if mem_pct >= 95.0 {
        emit_event(
            state,
            "warning",
            "memory",
            "High memory pressure",
            Some(&format!("Memory utilization is {mem_pct:.1}%")),
            3600,
        )
        .await;
    }
    Ok(())
}

/// Probe host power/UPS sensors via the privileged agent without failing the caller if unavailable.
pub async fn probe_power_quiet() -> Option<PowerSensorReport> {
    let val = sys::agent().ok()?.action(Op::PowerSensorsProbe).await.ok()?;
    serde_json::from_value(val).ok()
}

// ---------------------------------------------------------------------------
// Metrics History & CSV Export
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct HistoryQuery {
    /// `"1h"`, `"24h"`, `"7d"`, `"30d"`
    range: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct HistoryPoint {
    pub ts: i64,
    pub cpu_pct: f64,
    pub mem_pct: f64,
    pub temp_c: Option<f64>,
    pub rx_bps: i64,
    pub tx_bps: i64,
    pub power_watts: Option<f64>,
}

async fn load_history_points(pool: &SqlitePool, range: &str) -> Result<Vec<HistoryPoint>, sqlx::Error> {
    let now = db::now();
    match range {
        "1h" => {
            sqlx::query_as(
                "SELECT ts, cpu_pct, mem_pct, temp_c, rx_bps, tx_bps, power_watts
                 FROM metrics_samples WHERE ts >= ? ORDER BY ts ASC",
            )
            .bind(now - 3600)
            .fetch_all(pool)
            .await
        }
        "24h" => {
            sqlx::query_as(
                "SELECT ts, cpu_pct, mem_pct, temp_c, rx_bps, tx_bps, power_watts
                 FROM metrics_samples WHERE ts >= ? ORDER BY ts ASC",
            )
            .bind(now - 86_400)
            .fetch_all(pool)
            .await
        }
        "7d" => {
            sqlx::query_as(
                "SELECT ts, cpu_avg AS cpu_pct, mem_avg AS mem_pct, temp_max AS temp_c,
                        rx_bps_avg AS rx_bps, tx_bps_avg AS tx_bps, power_avg AS power_watts
                 FROM metrics_hourly WHERE ts >= ? ORDER BY ts ASC",
            )
            .bind(now - 7 * 86_400)
            .fetch_all(pool)
            .await
        }
        _ => {
            sqlx::query_as(
                "SELECT ts, cpu_avg AS cpu_pct, mem_avg AS mem_pct, temp_max AS temp_c,
                        rx_bps_avg AS rx_bps, tx_bps_avg AS tx_bps, power_avg AS power_watts
                 FROM metrics_hourly WHERE ts >= ? ORDER BY ts ASC",
            )
            .bind(now - 30 * 86_400)
            .fetch_all(pool)
            .await
        }
    }
}

pub async fn history(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<HistoryQuery>,
) -> ApiResult<Json<Value>> {
    let range = match q.range.as_deref().unwrap_or("24h") {
        "1h" => "1h",
        "7d" => "7d",
        "30d" => "30d",
        _ => "24h",
    };
    let points = load_history_points(&state.db, range).await?;
    let peak_cpu = points.iter().map(|p| p.cpu_pct).fold(0.0_f64, f64::max);
    let peak_mem = points.iter().map(|p| p.mem_pct).fold(0.0_f64, f64::max);
    let power = probe_power_quiet().await;

    Ok(Json(json!({
        "range": range,
        "count": points.len(),
        "peakCpu": (peak_cpu * 10.0).round() / 10.0,
        "peakMem": (peak_mem * 10.0).round() / 10.0,
        "points": points,
        "power": power,
    })))
}

pub async fn export_csv(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<HistoryQuery>,
) -> ApiResult<Response> {
    let range = match q.range.as_deref().unwrap_or("24h") {
        "1h" => "1h",
        "7d" => "7d",
        "30d" => "30d",
        _ => "24h",
    };
    let points = load_history_points(&state.db, range).await?;
    let mut csv = String::from("timestamp,cpu_pct,mem_pct,temp_c,rx_bps,tx_bps,power_watts\n");
    for p in points {
        let temp = p.temp_c.map(|v| format!("{v:.1}")).unwrap_or_default();
        let watts = p.power_watts.map(|v| format!("{v:.1}")).unwrap_or_default();
        csv.push_str(&format!(
            "{},{:.2},{:.2},{},{},{},{}\n",
            p.ts, p.cpu_pct, p.mem_pct, temp, p.rx_bps, p.tx_bps, watts
        ));
    }
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (header::CONTENT_DISPOSITION, "attachment; filename=\"feather-metrics.csv\""),
        ],
        csv,
    )
        .into_response())
}

pub async fn power_sensors(_user: AuthUser) -> ApiResult<Json<Value>> {
    let val = sys::agent()?.action(Op::PowerSensorsProbe).await?;
    Ok(Json(val))
}

// ---------------------------------------------------------------------------
// Unified Event Timeline
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct SystemEvent {
    pub id: i64,
    pub ts: i64,
    pub severity: String,
    pub category: String,
    pub title: String,
    pub detail: Option<String>,
    pub acknowledged: bool,
}

/// Insert an event (deduplicating identical title+category within `cooldown_secs`)
/// and notify matching channels outside quiet hours.
pub async fn emit_event(
    state: &AppState,
    severity: &str,
    category: &str,
    title: &str,
    detail: Option<&str>,
    cooldown_secs: i64,
) {
    let now = db::now();
    if cooldown_secs > 0 {
        let recent: Option<(i64,)> = sqlx::query_as(
            "SELECT id FROM system_events WHERE category = ? AND title = ? AND ts >= ? LIMIT 1",
        )
        .bind(category)
        .bind(title)
        .bind(now - cooldown_secs)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();
        if recent.is_some() {
            return;
        }
    }

    let _ = sqlx::query(
        "INSERT INTO system_events (ts, severity, category, title, detail) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(now)
    .bind(severity)
    .bind(category)
    .bind(title)
    .bind(detail)
    .execute(&state.db)
    .await;

    dispatch_notifications(state, severity, title, detail.unwrap_or("")).await;
}

pub async fn list_events(State(state): State<AppState>, _user: AuthUser) -> ApiResult<Json<Value>> {
    let events: Vec<SystemEvent> = sqlx::query_as(
        "SELECT id, ts, severity, category, title, detail, acknowledged != 0 AS acknowledged
         FROM system_events ORDER BY ts DESC, id DESC LIMIT 100",
    )
    .fetch_all(&state.db)
    .await?;
    let unread = events.iter().filter(|e| !e.acknowledged).count();
    Ok(Json(json!({ "events": events, "unread": unread })))
}

pub async fn ack_event(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let res = sqlx::query("UPDATE system_events SET acknowledged = 1 WHERE id = ?")
        .bind(id)
        .execute(&state.db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(Json(json!({ "ok": true })))
}

pub async fn ack_all_events(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    sqlx::query("UPDATE system_events SET acknowledged = 1 WHERE acknowledged = 0")
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------------------
// Notification Channels & Quiet Hours
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct NotificationChannelPublic {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub target: String,
    pub has_secret: bool,
    pub min_severity: String,
    pub enabled: bool,
    pub quiet_start_hour: Option<i64>,
    pub quiet_end_hour: Option<i64>,
    pub created_at: i64,
    pub last_sent_at: Option<i64>,
    pub last_error: Option<String>,
}

#[derive(sqlx::FromRow)]
struct ChannelRow {
    id: i64,
    kind: String,
    target: String,
    secret: Option<String>,
    min_severity: String,
    quiet_start_hour: Option<i64>,
    quiet_end_hour: Option<i64>,
}

pub fn severity_rank(s: &str) -> u8 {
    match s {
        "critical" => 3,
        "warning" => 2,
        _ => 1,
    }
}

/// Returns true if `current_hour` (0..23) falls within `[start, end)` (supports overnight wrap, e.g. 22 -> 7).
pub fn is_quiet_hour(current_hour: u8, start: Option<i64>, end: Option<i64>) -> bool {
    let (Some(s), Some(e)) = (start, end) else {
        return false;
    };
    if !(0..=23).contains(&s) || !(0..=23).contains(&e) || s == e {
        return false;
    }
    let h = i64::from(current_hour);
    if s < e {
        h >= s && h < e
    } else {
        h >= s || h < e
    }
}

fn current_utc_hour() -> u8 {
    ((db::now() / 3600) % 24) as u8
}

pub async fn list_channels(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let channels: Vec<NotificationChannelPublic> = sqlx::query_as(
        "SELECT id, name, kind, target,
                (secret IS NOT NULL AND secret != '') AS has_secret,
                min_severity, enabled != 0 AS enabled,
                quiet_start_hour, quiet_end_hour, created_at, last_sent_at, last_error
         FROM notification_channels ORDER BY id ASC",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!({ "channels": channels })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateChannelBody {
    name: String,
    kind: String,
    target: String,
    secret: Option<String>,
    #[serde(default = "default_warn")]
    min_severity: String,
    quiet_start_hour: Option<i64>,
    quiet_end_hour: Option<i64>,
}
fn default_warn() -> String {
    "warning".into()
}

fn validate_channel_target(kind: &str, target: &str) -> Result<(), AppError> {
    let t = target.trim();
    if t.is_empty() || t.len() > 512 || t.chars().any(char::is_control) {
        return Err(AppError::BadRequest("invalid notification target".into()));
    }
    match kind {
        "ntfy" | "webhook" => {
            if !t.starts_with("https://") && !t.starts_with("http://") {
                return Err(AppError::BadRequest(format!("{kind} target must start with https:// or http://")));
            }
        }
        "email" => {
            if !t.contains('@') || t.contains(' ') {
                return Err(AppError::BadRequest("email target must be a valid email address".into()));
            }
        }
        _ => return Err(AppError::BadRequest("channel kind must be ntfy, webhook, or email".into())),
    }
    Ok(())
}

pub async fn create_channel(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(body): Json<CreateChannelBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let name = body.name.trim().to_owned();
    if name.is_empty() || name.len() > 64 {
        return Err(AppError::BadRequest("channel name must be 1–64 characters".into()));
    }
    validate_channel_target(&body.kind, &body.target)?;
    if !matches!(body.min_severity.as_str(), "info" | "warning" | "critical") {
        return Err(AppError::BadRequest("minSeverity must be info, warning, or critical".into()));
    }
    if let Some(h) = body.quiet_start_hour
        && !(0..=23).contains(&h)
    {
        return Err(AppError::BadRequest("quietStartHour must be 0–23".into()));
    }
    if let Some(h) = body.quiet_end_hour
        && !(0..=23).contains(&h)
    {
        return Err(AppError::BadRequest("quietEndHour must be 0–23".into()));
    }

    let sealed_secret = match body.secret.as_deref().filter(|s| !s.is_empty()) {
        Some(s) => Some(state.keys.seal_secret(s).map_err(|e| AppError::Internal(anyhow::anyhow!(e)))?),
        None => None,
    };
    let res = sqlx::query(
        "INSERT INTO notification_channels
            (name, kind, target, secret, min_severity, quiet_start_hour, quiet_end_hour, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&name)
    .bind(&body.kind)
    .bind(body.target.trim())
    .bind(sealed_secret.as_deref())
    .bind(&body.min_severity)
    .bind(body.quiet_start_hour)
    .bind(body.quiet_end_hour)
    .bind(db::now())
    .execute(&state.db)
    .await
    .map_err(|_| AppError::Conflict(format!("notification channel `{name}` already exists")))?;

    db::audit(&state.db, Some(&user.username), "alerts.channel_added", Some(&name), Some(addr.ip())).await;
    Ok(Json(json!({ "id": res.last_insert_rowid() })))
}

#[derive(Deserialize)]
pub struct ToggleChannelBody {
    enabled: bool,
}

pub async fn toggle_channel(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
    Json(body): Json<ToggleChannelBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let res = sqlx::query("UPDATE notification_channels SET enabled = ? WHERE id = ?")
        .bind(i64::from(body.enabled))
        .bind(id)
        .execute(&state.db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete_channel(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let res = sqlx::query("DELETE FROM notification_channels WHERE id = ?")
        .bind(id)
        .execute(&state.db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    db::audit(&state.db, Some(&user.username), "alerts.channel_deleted", Some(&id.to_string()), Some(addr.ip())).await;
    Ok(Json(json!({ "deleted": true })))
}

pub async fn test_channel(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let row: Option<ChannelRow> = sqlx::query_as(
        "SELECT id, kind, target, secret, min_severity, quiet_start_hour, quiet_end_hour
         FROM notification_channels WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    let Some(ch) = row else {
        return Err(AppError::NotFound);
    };
    match send_one(&state, &ch, "info", "Feather OS test notification", "Notification channel is configured and reachable.").await {
        Ok(()) => Ok(Json(json!({ "sent": true }))),
        Err(msg) => Ok(Json(json!({ "sent": false, "error": msg }))),
    }
}

async fn dispatch_notifications(state: &AppState, severity: &str, title: &str, detail: &str) {
    let rows: Vec<ChannelRow> = sqlx::query_as(
        "SELECT id, kind, target, secret, min_severity, quiet_start_hour, quiet_end_hour
         FROM notification_channels WHERE enabled != 0",
    )
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();

    let hour = current_utc_hour();
    let rank = severity_rank(severity);
    for ch in rows {
        if rank < severity_rank(&ch.min_severity) {
            continue;
        }
        // Critical alerts bypass quiet hours; info/warning honor quiet hours.
        if severity != "critical" && is_quiet_hour(hour, ch.quiet_start_hour, ch.quiet_end_hour) {
            continue;
        }
        let _ = send_one(state, &ch, severity, title, detail).await;
    }
}

async fn send_one(
    state: &AppState,
    ch: &ChannelRow,
    severity: &str,
    title: &str,
    detail: &str,
) -> Result<(), String> {
    let opened_secret = ch.secret.as_deref().and_then(|s| state.keys.open_secret(s));
    let res = match ch.kind.as_str() {
        "ntfy" => {
            let mut req = state
                .http
                .post(&ch.target)
                .timeout(Duration::from_secs(10))
                .header("Title", title)
                .header("Priority", if severity == "critical" { "5" } else if severity == "warning" { "4" } else { "3" })
                .body(detail.to_owned());
            if let Some(sec) = opened_secret.as_deref() {
                req = req.bearer_auth(sec);
            }
            req.send().await.map_err(|e| e.to_string()).and_then(|r| {
                if r.status().is_success() {
                    Ok(())
                } else {
                    Err(format!("ntfy HTTP {}", r.status()))
                }
            })
        }
        "webhook" => {
            let payload = json!({
                "source": "feather-os",
                "severity": severity,
                "title": title,
                "detail": detail,
                "ts": db::now(),
            });
            let mut req = state
                .http
                .post(&ch.target)
                .timeout(Duration::from_secs(10))
                .header("Content-Type", "application/json")
                .body(payload.to_string());
            if let Some(sec) = opened_secret.as_deref() {
                req = req.header("X-Feather-Secret", sec);
            }
            req.send().await.map_err(|e| e.to_string()).and_then(|r| {
                if r.status().is_success() {
                    Ok(())
                } else {
                    Err(format!("webhook HTTP {}", r.status()))
                }
            })
        }
        "email" => Err("SMTP mail relay is not configured on this host (configure msmtp/sendmail on Debian or use ntfy/webhook).".into()),
        _ => Err("unsupported channel kind".into()),
    };

    let now = db::now();
    match &res {
        Ok(()) => {
            let _ = sqlx::query("UPDATE notification_channels SET last_sent_at = ?, last_error = NULL WHERE id = ?")
                .bind(now)
                .bind(ch.id)
                .execute(&state.db)
                .await;
        }
        Err(err) => {
            let _ = sqlx::query("UPDATE notification_channels SET last_error = ? WHERE id = ?")
                .bind(err)
                .bind(ch.id)
                .execute(&state.db)
                .await;
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_hours_handles_overnight_and_daytime_windows() {
        // Overnight 22:00 -> 07:00
        assert!(is_quiet_hour(22, Some(22), Some(7)));
        assert!(is_quiet_hour(23, Some(22), Some(7)));
        assert!(is_quiet_hour(0, Some(22), Some(7)));
        assert!(is_quiet_hour(6, Some(22), Some(7)));
        assert!(!is_quiet_hour(7, Some(22), Some(7)));
        assert!(!is_quiet_hour(14, Some(22), Some(7)));

        // Daytime 09:00 -> 17:00
        assert!(is_quiet_hour(9, Some(9), Some(17)));
        assert!(is_quiet_hour(16, Some(9), Some(17)));
        assert!(!is_quiet_hour(17, Some(9), Some(17)));
        assert!(!is_quiet_hour(8, Some(9), Some(17)));

        // Unset / equal
        assert!(!is_quiet_hour(12, None, None));
        assert!(!is_quiet_hour(12, Some(10), Some(10)));
    }
}

#[derive(Deserialize)]
pub struct Threshold { mount: String, percent: u8 }

pub async fn set_volume_threshold(user: AuthUser, State(state): State<AppState>, Json(t): Json<Threshold>) -> ApiResult<StatusCode> {
    user.require_admin()?;
    if !(1..100).contains(&t.percent) || !state.telemetry.borrow().disks.iter().any(|v| v.mount_point == t.mount) {
        return Err(AppError::BadRequest("Choose a mounted volume and a threshold from 1 to 99 percent used".into()));
    }
    sqlx::query("INSERT OR REPLACE INTO volume_thresholds(mount,percent) VALUES(?,?)")
        .bind(t.mount).bind(t.percent).execute(&state.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn volume_forecasts(_user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let disks = state.telemetry.borrow().disks.clone();
    let mut result = Vec::new();
    for disk in disks {
        let threshold: i64 = sqlx::query_scalar("SELECT percent FROM volume_thresholds WHERE mount=?")
            .bind(&disk.mount_point).fetch_optional(&state.db).await?.unwrap_or(90);
        let history: Vec<(i64,i64)> = sqlx::query_as(
            "SELECT ts,free FROM volume_history WHERE mount=? AND device=? AND capacity=? AND ts>=? ORDER BY ts")
            .bind(&disk.mount_point).bind(&disk.name).bind(disk.total as i64).bind(db::now()-30*86400)
            .fetch_all(&state.db).await?;
        let headroom = disk.available as f64 - disk.total as f64 * (100-threshold) as f64 / 100.0;
        let days = forecast_days(&history, headroom);
        result.push(json!({"mount":disk.mount_point,"device":disk.name,"free":disk.available,
            "threshold":threshold,"history":history,"days":days}));
    }
    Ok(Json(json!(result)))
}

fn forecast_days(history: &[(i64,i64)], headroom: f64) -> Option<f64> {
    if headroom <= 0.0 { return Some(0.0); }
    let first = history.first()?.0;
    if history.len() < 24 || history.last()?.0-first < 86400 { return None; }
    let n = history.len() as f64;
    let x_mean = history.iter().map(|(t,_)| (t-first) as f64).sum::<f64>() / n;
    let y_mean = history.iter().map(|(_,f)| *f as f64).sum::<f64>() / n;
    let (mut covariance, mut variance) = (0.0,0.0);
    for &(t,free) in history {
        let x = (t-first) as f64 - x_mean;
        covariance += x*(free as f64-y_mean);
        variance += x*x;
    }
    let rate = -covariance / variance;
    (rate > 0.0).then(|| headroom / rate / 86400.0)
}

#[cfg(test)]
mod forecast_tests {
    use super::forecast_days;
    #[test]
    fn projection_requires_a_sustained_decline() {
        let mut history:Vec<_> = (0..25).map(|h| (h*3600,10000-h*10)).collect();
        assert_eq!(forecast_days(&history[..20],240.0),None);
        assert_eq!(forecast_days(&history,240.0),Some(1.0));
        for (_,free) in &mut history { *free=123; }
        assert_eq!(forecast_days(&history,240.0),None);
        assert_eq!(forecast_days(&history,-1.0),Some(0.0));
    }
}
