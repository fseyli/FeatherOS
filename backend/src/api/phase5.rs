//! Milestone M9 (Spec Phase 5):
//! - Overview Trust Panel ("Am I safe?" live posture summary)
//! - Maintenance windows & energy scheduling
//! - Ransomware tripwire canary monitor (SHA-256 decoy verification + critical alerting)
//! - Storage tiering policies (hot -> cold with safe dry-run preview)
//! - HA replication rules bound to Feather Mesh peers
//! - Feather Lab disposable canary stack sandboxes + 1-click reversible promote
//! - Optional Local AI sysext / runtime probe (honest, never fabricated).

use std::{
    net::SocketAddr,
    path::Path,
    time::{Duration, SystemTime},
};

use axum::{
    Json,
    extract::{ConnectInfo, Path as UrlPath, State},
};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{files::Root, pulse::emit_event, security, stacks};
use crate::{
    auth::AuthUser,
    compose, db,
    error::{ApiResult, AppError},
    state::AppState,
};

// ---------------------------------------------------------------------------
// 1. Overview Trust Panel ("Am I safe?")
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrustItem {
    pub id: String,
    pub label: String,
    /// `"ok"`, `"warn"`, or `"critical"`
    pub state: String,
    pub detail: String,
    pub route: String,
}

fn age(ts: Option<i64>, now: i64) -> String {
    ts.map(|t| format!("{}h ago", (now-t).max(0)/3600)).unwrap_or_else(|| "never".into())
}

pub async fn trust_summary(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Value>> {
    let fw_enabled = security::load_firewall_config(&state.db).await.map(|c| c.enabled).unwrap_or(false);
    let totp_row: Option<(i64,)> = sqlx::query_as("SELECT totp_enabled FROM users WHERE username = ?")
        .bind(&user.username)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();
    let totp_on = totp_row.is_some_and(|(v,)| v != 0) || super::approvals::login_needs_phone(&state, user.id).await.unwrap_or(false);

    let (last_backup,last_drill) = super::backups::protection_times(&state.db).await?;
    let now = db::now();
    let canary_counts: (i64, i64) = sqlx::query_as(
        "SELECT COALESCE(SUM(CASE WHEN status = 'armed' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN status != 'armed' THEN 1 ELSE 0 END), 0)
         FROM ransomware_canaries",
    )
    .fetch_one(&state.db)
    .await
    .unwrap_or((0, 0));

    let unread_crit: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM system_events WHERE acknowledged = 0 AND severity = 'critical'",
    )
    .fetch_one(&state.db)
    .await
    .unwrap_or((0,));

    let items = vec![
        TrustItem {
            id: "backups".into(),
            label: "Backups".into(),
            state: if last_backup.is_some_and(|t| now-t < 86_400*7) && last_drill.is_some_and(|t| now-t < 86_400*35) { "ok" } else { "warn" }.into(),
            detail: format!("Last backup {} · verified restore {}", age(last_backup, now), age(last_drill, now)),
            route: "backup".into(),
        },
        TrustItem {
            id: "security".into(),
            label: "Security".into(),
            state: if fw_enabled && totp_on { "ok" } else { "warn" }.into(),
            detail: format!(
                "Firewall {} · 2FA {}",
                if fw_enabled { "on" } else { "off" },
                if totp_on { "on" } else { "off" }
            ),
            route: "settings".into(),
        },
        TrustItem {
            id: "tripwires".into(),
            label: "Tripwires".into(),
            state: if canary_counts.1 > 0 {
                "critical"
            } else if canary_counts.0 > 0 {
                "ok"
            } else {
                "warn"
            }
            .into(),
            detail: if canary_counts.1 > 0 {
                format!("{} canary alert(s) triggered!", canary_counts.1)
            } else if canary_counts.0 > 0 {
                format!("{} share canary armed", canary_counts.0)
            } else {
                "No ransomware canaries planted".into()
            },
            route: "settings".into(),
        },
        TrustItem {
            id: "alerts".into(),
            label: "Health & Alerts".into(),
            state: if unread_crit.0 > 0 { "critical" } else { "ok" }.into(),
            detail: if unread_crit.0 > 0 {
                format!("{} unread critical alert(s)", unread_crit.0)
            } else {
                "No unread critical alerts".into()
            },
            route: "monitor".into(),
        },
    ];

    let overall = if items.iter().any(|i| i.state == "critical") {
        "critical"
    } else if items.iter().any(|i| i.state == "warn") {
        "attention"
    } else {
        "safe"
    };

    Ok(Json(json!({ "overall": overall, "items": items })))
}

// ---------------------------------------------------------------------------
// 2. Maintenance Windows & Energy Scheduling
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct MaintenanceWindow {
    pub start_hour: i64,
    pub end_hour: i64,
    pub energy_mode: String,
    pub rtcwake_enabled: bool,
    pub wake_hour: i64,
    pub shutdown_hour: i64,
    pub enabled: bool,
    pub updated_at: i64,
}

pub fn in_maintenance_window(hour: u8, start: i64, end: i64) -> bool {
    let h = i64::from(hour);
    if start == end {
        return false;
    }
    if start < end {
        h >= start && h < end
    } else {
        h >= start || h < end
    }
}

pub async fn get_energy(State(state): State<AppState>, _user: AuthUser) -> ApiResult<Json<Value>> {
    let row: Option<MaintenanceWindow> = sqlx::query_as(
        "SELECT start_hour, end_hour, energy_mode, rtcwake_enabled != 0 AS rtcwake_enabled,
                wake_hour, shutdown_hour, enabled != 0 AS enabled, updated_at
         FROM maintenance_windows WHERE id = 1",
    )
    .fetch_optional(&state.db)
    .await?;

    let w = row.unwrap_or(MaintenanceWindow {
        start_hour: 2,
        end_hour: 5,
        energy_mode: "balanced".into(),
        rtcwake_enabled: false,
        wake_hour: 6,
        shutdown_hour: 23,
        enabled: true,
        updated_at: 0,
    });
    let utc_hour = ((db::now() / 3600) % 24) as u8;
    let active_now = w.enabled && in_maintenance_window(utc_hour, w.start_hour, w.end_hour);
    let mut val = serde_json::to_value(w).map_err(|e| AppError::Internal(e.into()))?;
    if let Some(map) = val.as_object_mut() {
        map.insert("currentlyInWindow".into(), json!(active_now));
    }
    Ok(Json(val))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateEnergyBody {
    start_hour: i64,
    end_hour: i64,
    energy_mode: String,
    rtcwake_enabled: bool,
    wake_hour: i64,
    shutdown_hour: i64,
    enabled: bool,
}

pub async fn update_energy(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(body): Json<UpdateEnergyBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    for h in [body.start_hour, body.end_hour, body.wake_hour, body.shutdown_hour] {
        if !(0..=23).contains(&h) {
            return Err(AppError::BadRequest("hours must be between 0 and 23".into()));
        }
    }
    if !matches!(body.energy_mode.as_str(), "balanced" | "quiet_day" | "night_heavy" | "offpeak_only") {
        return Err(AppError::BadRequest("invalid energyMode".into()));
    }
    sqlx::query(
        "INSERT OR REPLACE INTO maintenance_windows
            (id, start_hour, end_hour, energy_mode, rtcwake_enabled, wake_hour, shutdown_hour, enabled, updated_at)
         VALUES (1, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(body.start_hour)
    .bind(body.end_hour)
    .bind(&body.energy_mode)
    .bind(i64::from(body.rtcwake_enabled))
    .bind(body.wake_hour)
    .bind(body.shutdown_hour)
    .bind(i64::from(body.enabled))
    .bind(db::now())
    .execute(&state.db)
    .await?;

    db::audit(&state.db, Some(&user.username), "energy.window_updated", Some(&body.energy_mode), Some(addr.ip())).await;
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------------------
// 3. Ransomware Tripwire Canary Monitor
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct CanaryRecord {
    pub id: i64,
    pub share_path: String,
    pub canary_relpath: String,
    pub sha256_expected: String,
    pub status: String,
    pub last_checked_at: Option<i64>,
    pub triggered_at: Option<i64>,
    pub created_at: i64,
}

fn sha256_file(path: &Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    Ok(hex::encode(Sha256::digest(&bytes)))
}

pub fn spawn_canary_monitor(state: AppState) {
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(15)).await;
        loop {
            let _ = verify_all_canaries_inner(&state).await;
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    });
}

async fn verify_all_canaries_inner(state: &AppState) -> ApiResult<(usize, usize)> {
    let rows: Vec<CanaryRecord> = sqlx::query_as(
        "SELECT id, share_path, canary_relpath, sha256_expected, status, last_checked_at, triggered_at, created_at
         FROM ransomware_canaries",
    )
    .fetch_all(&state.db)
    .await?;
    if rows.is_empty() {
        return Ok((0, 0));
    }
    let root = Root::open(state)?;
    let now = db::now();
    let mut armed = 0usize;
    let mut triggered = 0usize;

    for row in rows {
        let dir = match root.existing(&row.share_path) {
            Ok(p) => p,
            Err(_) => {
                triggered += 1;
                let _ = sqlx::query("UPDATE ransomware_canaries SET status = 'missing', last_checked_at = ?, triggered_at = COALESCE(triggered_at, ?) WHERE id = ?")
                    .bind(now)
                    .bind(now)
                    .bind(row.id)
                    .execute(&state.db)
                    .await;
                continue;
            }
        };
        let file = dir.join(&row.canary_relpath);
        let next_status = match sha256_file(&file) {
            Ok(actual) if actual == row.sha256_expected => {
                armed += 1;
                "armed"
            }
            Ok(_) => {
                triggered += 1;
                "triggered"
            }
            Err(_) => {
                triggered += 1;
                "missing"
            }
        };
        let _ = sqlx::query(
            "UPDATE ransomware_canaries SET status = ?, last_checked_at = ?,
                    triggered_at = CASE WHEN ? != 'armed' THEN COALESCE(triggered_at, ?) ELSE NULL END
             WHERE id = ?",
        )
        .bind(next_status)
        .bind(now)
        .bind(next_status)
        .bind(now)
        .bind(row.id)
        .execute(&state.db)
        .await;

        if next_status != "armed" {
            emit_event(
                state,
                "critical",
                "security",
                &format!("Ransomware tripwire triggered in {}", row.share_path),
                Some(&format!("Canary `{}` status={next_status}. Isolate affected SMB/NFS clients immediately.", row.canary_relpath)),
                300,
            )
            .await;
        }
    }
    Ok((armed, triggered))
}

pub async fn list_canaries(State(state): State<AppState>, _user: AuthUser) -> ApiResult<Json<Value>> {
    let canaries: Vec<CanaryRecord> = sqlx::query_as(
        "SELECT id, share_path, canary_relpath, sha256_expected, status, last_checked_at, triggered_at, created_at
         FROM ransomware_canaries ORDER BY id ASC",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!({ "canaries": canaries })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlantCanaryBody {
    share_path: String,
}

pub async fn plant_canary(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(body): Json<PlantCanaryBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let root = Root::open(&state)?;
    let dir = root.existing(&body.share_path)?;
    if !dir.is_dir() {
        return Err(AppError::BadRequest("tripwire target must be an existing folder under /DATA".into()));
    }
    let vpath = root.to_virtual(&dir);
    let mut rnd = [0u8; 6];
    OsRng.fill_bytes(&mut rnd);
    let rel = format!(".feather-canary-{}.txt", hex::encode(rnd));
    let full = dir.join(&rel);
    let content = format!(
        "FEATHER OS RANSOMWARE TRIPWIRE CANARY — DO NOT MODIFY OR DELETE\npath={vpath}\ntoken={}\n",
        hex::encode(rnd)
    );
    std::fs::write(&full, content.as_bytes()).map_err(|e| AppError::Internal(e.into()))?;
    let hash = hex::encode(Sha256::digest(content.as_bytes()));
    let now = db::now();

    let res = sqlx::query(
        "INSERT INTO ransomware_canaries (share_path, canary_relpath, sha256_expected, status, last_checked_at, created_at)
         VALUES (?, ?, ?, 'armed', ?, ?)",
    )
    .bind(&vpath)
    .bind(&rel)
    .bind(&hash)
    .bind(now)
    .bind(now)
    .execute(&state.db)
    .await
    .map_err(|_| AppError::Conflict(format!("tripwire already planted in `{vpath}`")))?;

    db::audit(&state.db, Some(&user.username), "security.canary_planted", Some(&vpath), Some(addr.ip())).await;
    Ok(Json(json!({ "id": res.last_insert_rowid(), "sharePath": vpath, "canaryFile": rel })))
}

pub async fn verify_canaries(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let (armed, triggered) = verify_all_canaries_inner(&state).await?;
    Ok(Json(json!({ "armed": armed, "triggered": triggered })))
}

pub async fn delete_canary(
    State(state): State<AppState>,
    user: AuthUser,
    UrlPath(id): UrlPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT share_path, canary_relpath FROM ransomware_canaries WHERE id = ?")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
    let Some((vpath, rel)) = row else {
        return Err(AppError::NotFound);
    };
    if let Ok(root) = Root::open(&state)
        && let Ok(dir) = root.existing(&vpath)
    {
        let _ = std::fs::remove_file(dir.join(rel));
    }
    sqlx::query("DELETE FROM ransomware_canaries WHERE id = ?").bind(id).execute(&state.db).await?;
    Ok(Json(json!({ "deleted": true })))
}

// ---------------------------------------------------------------------------
// 4. Storage Tiering Policies (Hot -> Cold with Safe Dry-Run)
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct TierPolicy {
    pub id: i64,
    pub name: String,
    pub hot_path: String,
    pub cold_path: String,
    pub min_age_days: i64,
    pub min_size_mb: i64,
    pub dry_run: bool,
    pub enabled: bool,
    pub last_run_at: Option<i64>,
    pub last_moved_count: i64,
    pub last_summary: Option<String>,
    pub created_at: i64,
}

pub async fn list_tier_policies(State(state): State<AppState>, _user: AuthUser) -> ApiResult<Json<Value>> {
    let policies: Vec<TierPolicy> = sqlx::query_as(
        "SELECT id, name, hot_path, cold_path, min_age_days, min_size_mb,
                dry_run != 0 AS dry_run, enabled != 0 AS enabled,
                last_run_at, last_moved_count, last_summary, created_at
         FROM storage_tier_policies ORDER BY id ASC",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!({ "policies": policies })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateTierBody {
    name: String,
    hot_path: String,
    cold_path: String,
    #[serde(default = "default_30")]
    min_age_days: i64,
    #[serde(default = "default_50")]
    min_size_mb: i64,
    #[serde(default = "default_true")]
    dry_run: bool,
}
fn default_30() -> i64 { 30 }
fn default_50() -> i64 { 50 }
fn default_true() -> bool { true }

pub async fn create_tier_policy(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<CreateTierBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let name = body.name.trim().to_owned();
    if name.is_empty() || name.len() > 64 {
        return Err(AppError::BadRequest("policy name must be 1–64 characters".into()));
    }
    let root = Root::open(&state)?;
    let hot = root.existing(&body.hot_path)?;
    let cold = root.existing(&body.cold_path)?;
    if !hot.is_dir() || !cold.is_dir() || hot == cold {
        return Err(AppError::BadRequest("hotPath and coldPath must be two distinct existing folders under /DATA".into()));
    }
    let hot_v = root.to_virtual(&hot);
    let cold_v = root.to_virtual(&cold);
    let res = sqlx::query(
        "INSERT INTO storage_tier_policies (name, hot_path, cold_path, min_age_days, min_size_mb, dry_run, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&name)
    .bind(&hot_v)
    .bind(&cold_v)
    .bind(body.min_age_days.clamp(0, 3650))
    .bind(body.min_size_mb.clamp(0, 1_000_000))
    .bind(i64::from(body.dry_run))
    .bind(db::now())
    .execute(&state.db)
    .await
    .map_err(|_| AppError::Conflict(format!("tiering policy `{name}` already exists")))?;
    Ok(Json(json!({ "id": res.last_insert_rowid() })))
}

pub async fn run_tier_policy(
    State(state): State<AppState>,
    user: AuthUser,
    UrlPath(id): UrlPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let row: Option<(String, String, i64, i64, i64)> = sqlx::query_as(
        "SELECT hot_path, cold_path, min_age_days, min_size_mb, dry_run FROM storage_tier_policies WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    let Some((hot_v, cold_v, min_age_days, min_size_mb, dry_run)) = row else {
        return Err(AppError::NotFound);
    };

    let root = Root::open(&state)?;
    let hot = root.existing(&hot_v)?;
    let cold = root.existing(&cold_v)?;
    let min_bytes = (min_size_mb.max(0) as u64) * 1024 * 1024;
    let min_age = Duration::from_secs((min_age_days.max(0) as u64) * 86_400);
    let now_sys = SystemTime::now();

    let mut matched = Vec::new();
    let mut total_bytes = 0u64;
    if let Ok(rd) = std::fs::read_dir(&hot) {
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let fname = entry.file_name().to_string_lossy().into_owned();
            if fname.starts_with('.') {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            let age = meta.modified().ok().and_then(|m| now_sys.duration_since(m).ok()).unwrap_or_default();
            if meta.len() >= min_bytes && age >= min_age {
                total_bytes += meta.len();
                if dry_run == 0 {
                    let dest = cold.join(&fname);
                    if !dest.exists() && std::fs::rename(&p, &dest).is_ok() {
                        matched.push(fname);
                    }
                } else {
                    matched.push(fname);
                }
            }
        }
    }

    let summary = if dry_run != 0 {
        format!("Dry-run: {} eligible file(s) ({} bytes) would move {} -> {}", matched.len(), total_bytes, hot_v, cold_v)
    } else {
        format!("Moved {} file(s) ({} bytes) from {} -> {}", matched.len(), total_bytes, hot_v, cold_v)
    };
    let _ = sqlx::query("UPDATE storage_tier_policies SET last_run_at = ?, last_moved_count = ?, last_summary = ? WHERE id = ?")
        .bind(db::now())
        .bind(matched.len() as i64)
        .bind(&summary)
        .bind(id)
        .execute(&state.db)
        .await;

    Ok(Json(json!({
        "dryRun": dry_run != 0,
        "count": matched.len(),
        "totalBytes": total_bytes,
        "files": matched,
        "summary": summary,
    })))
}

pub async fn delete_tier_policy(
    State(state): State<AppState>,
    user: AuthUser,
    UrlPath(id): UrlPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let res = sqlx::query("DELETE FROM storage_tier_policies WHERE id = ?").bind(id).execute(&state.db).await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(Json(json!({ "deleted": true })))
}

// ---------------------------------------------------------------------------
// 5. HA / Multi-Node Replication Schedules
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct HaReplication {
    pub id: i64,
    pub name: String,
    pub peer_id: i64,
    pub peer_name: String,
    pub source_path: String,
    pub target_path: String,
    pub schedule: String,
    pub mode: String,
    pub enabled: bool,
    pub last_sync_at: Option<i64>,
    pub last_seen_at: Option<i64>,
    pub last_status: String,
    pub last_summary: Option<String>,
}

pub async fn list_ha(State(state): State<AppState>, _user: AuthUser) -> ApiResult<Json<Value>> {
    let rules: Vec<HaReplication> = sqlx::query_as(
        "SELECT h.id, h.name, h.peer_id, p.name AS peer_name, h.source_path, h.target_path,
                h.schedule, h.mode, h.enabled != 0 AS enabled, h.last_sync_at, h.last_seen_at, h.last_status, h.last_summary
         FROM ha_replications h JOIN mesh_peers p ON p.id = h.peer_id ORDER BY h.id ASC",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!({ "replications": rules })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateHaBody {
    name: String,
    peer_id: i64,
    source_path: String,
    target_path: String,
    #[serde(default = "default_daily")]
    schedule: String,
    #[serde(default = "default_mode")]
    mode: String,
}
fn default_daily() -> String { "daily".into() }
fn default_mode() -> String { "restic_sync".into() }

pub async fn create_ha(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<CreateHaBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let name = body.name.trim().to_owned();
    if name.is_empty() || name.len() > 64 {
        return Err(AppError::BadRequest("replication name must be 1–64 characters".into()));
    }
    if !matches!(body.mode.as_str(), "zfs_send" | "restic_sync" | "blueprint_sync") {
        return Err(AppError::BadRequest("invalid replication mode".into()));
    }
    if body.schedule != "manual" && crate::scheduler::schedule_interval_secs(&body.schedule).is_none() {
        return Err(AppError::BadRequest("Unknown replication schedule".into()));
    }
    if body.mode == "restic_sync" {
        let address: String = sqlx::query_scalar("SELECT address FROM mesh_peers WHERE id=?")
            .bind(body.peer_id).fetch_optional(&state.db).await?.ok_or(AppError::NotFound)?;
        replication_destination(&state,&address,body.source_path.trim(),body.target_path.trim()).await?;
    }
    let res = sqlx::query(
        "INSERT INTO ha_replications (name, peer_id, source_path, target_path, schedule, mode, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&name)
    .bind(body.peer_id)
    .bind(body.source_path.trim())
    .bind(body.target_path.trim())
    .bind(&body.schedule)
    .bind(&body.mode)
    .bind(db::now())
    .execute(&state.db)
    .await
    .map_err(|_| AppError::Conflict(format!("replication `{name}` already exists or peer not found")))?;
    Ok(Json(json!({ "id": res.last_insert_rowid() })))
}

pub async fn sync_ha(
    State(state): State<AppState>,
    user: AuthUser,
    UrlPath(id): UrlPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    Ok(Json(check_peer(&state, id).await?))
}

pub(crate) async fn check_peer(state: &AppState, id: i64) -> ApiResult<Value> {
    let guard = state.lock_stack(&format!("__replication_{id}"))?;
    type Peer = (String, String, String, String, String);
    let row: Option<Peer> = sqlx::query_as(
        "SELECT h.mode, p.address, p.name, h.source_path, h.target_path FROM ha_replications h JOIN mesh_peers p ON p.id = h.peer_id WHERE h.id = ?",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    let Some((mode, peer_addr, peer_name, source, target)) = row else {
        return Err(AppError::NotFound);
    };

    let health_ok = state
        .http
        .get(format!("{peer_addr}/api/v1/health"))
        .timeout(Duration::from_secs(5))
        .send()
        .await
        .is_ok_and(|r| r.status().is_success());

    if !health_ok {
        let message = format!("Peer {peer_name} is unreachable");
        record_peer_check(&state.db, id, false, "failed", &message).await?;
        return Ok(json!({"status":"failed","summary":message}));
    }
    if mode != "restic_sync" {
        let message = format!("Peer {peer_name} is reachable. {mode} transfer is unavailable.");
        record_peer_check(&state.db, id, true, "partial", &message).await?;
        return Ok(json!({"status":"partial","summary":message}));
    }
    let (destination, key_id) = match replication_destination(state, &peer_addr, &source, &target).await {
        Ok(destination) => destination,
        Err(err) => {
            let message = err.to_string();
            record_peer_check(&state.db, id, true, "failed", &message).await?;
            return Ok(json!({"status":"failed","summary":message}));
        }
    };
    let destination_guard = state.lock_stack(&format!("__backup_dest_{destination}"))?;
    let message = "Sending a snapshot to the configured restic repository";
    record_peer_check(&state.db, id, true, "running", message).await?;
    let db = state.db.clone();
    tokio::spawn(async move {
        let (_rule, _destination) = (guard, destination_guard);
        let op = feather_core::protocol::Op::BackupRun {
            key_id, kind: "feather".into(), target, sources: vec![source],
            app_aware: false, keep_daily: 0, keep_weekly: 0, keep_monthly: 0,
        };
        let outcome = replication_result(op).await;
        if let Err(err) = save_replication_result(&db, id, outcome.as_deref(), db::now()).await {
            tracing::error!(id, %err, "could not save replication result");
        }
    });
    Ok(json!({"status":"running","summary":message}))
}

async fn record_peer_check(pool: &sqlx::SqlitePool, id: i64, online: bool, status: &str, summary: &str) -> Result<(), sqlx::Error> {
    let now = db::now();
    sqlx::query("UPDATE ha_replications SET last_checked_at=?, last_seen_at=CASE WHEN ? THEN ? ELSE last_seen_at END,
        last_status=?, last_summary=? WHERE id=?")
        .bind(now).bind(online).bind(now).bind(status).bind(summary).bind(id).execute(pool).await?;
    Ok(())
}

async fn replication_destination(state: &AppState, peer_url: &str, source: &str, target: &str) -> ApiResult<(i64, String)> {
    feather_core::backup::validate_source_paths(&[source.to_owned()])?;
    let repo_address = target.strip_prefix("rest:https://")
        .ok_or_else(|| AppError::BadRequest("Configure a Feather destination with a rest:https:// repository URL".into()))?;
    let repo = reqwest::Url::parse(&format!("https://{repo_address}"))
        .map_err(|_| AppError::BadRequest("Invalid repository URL".into()))?;
    let peer = reqwest::Url::parse(peer_url).map_err(|_| AppError::BadRequest("Invalid peer URL".into()))?;
    if repo.host_str() != peer.host_str() {
        return Err(AppError::BadRequest("The repository hostname must match the paired peer".into()));
    }
    sqlx::query_as("SELECT id,key_id FROM backup_destinations WHERE target=? AND kind='feather' ORDER BY id LIMIT 1")
        .bind(target).fetch_optional(&state.db).await?
        .ok_or_else(|| AppError::BadRequest("Register the peer repository as a Feather backup destination first".into()))
}

async fn replication_result(op: feather_core::protocol::Op) -> Option<String> {
    use feather_core::protocol::Event;
    let result = async { Ok::<_, AppError>(crate::sys::agent()?.call(op).await?) }.await;
    let mut events = match result {
        Ok(events) => events,
        Err(_) => return Some("Could not start the repository transfer".into()),
    };
    while let Some(event) = events.recv().await {
        match event {
            Event::Value { .. } | Event::Exit { code: 0 } => return None,
            Event::Exit { code } => return Some(format!("Repository transfer exited with code {code}")),
            Event::Error { .. } => return Some("Repository transfer failed".into()),
            _ => {}
        }
    }
    Some("Transfer outcome unknown after agent disconnected".into())
}

async fn save_replication_result(pool: &sqlx::SqlitePool, id: i64, error: Option<&str>, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE ha_replications SET last_sync_at=CASE WHEN ? THEN ? ELSE last_sync_at END,
        last_status=?,last_summary=? WHERE id=?")
        .bind(error.is_none()).bind(now).bind(if error.is_some() { "failed" } else { "success" })
        .bind(error.unwrap_or("Restic snapshot saved to peer repository")).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn delete_ha(
    State(state): State<AppState>,
    user: AuthUser,
    UrlPath(id): UrlPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let res = sqlx::query("DELETE FROM ha_replications WHERE id = ?").bind(id).execute(&state.db).await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(Json(json!({ "deleted": true })))
}

// ---------------------------------------------------------------------------
// 6. Feather Lab (Canary App Sandboxes) & Optional Local AI Status
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct LabSandbox {
    pub id: i64,
    pub name: String,
    pub source_stack: String,
    pub sandbox_stack: String,
    pub status: String,
    pub notes: Option<String>,
    pub created_by: Option<String>,
    pub created_at: i64,
}

pub async fn list_lab(State(state): State<AppState>, _user: AuthUser) -> ApiResult<Json<Value>> {
    let sandboxes: Vec<LabSandbox> = sqlx::query_as(
        "SELECT id, name, source_stack, sandbox_stack, status, notes, created_by, created_at
         FROM lab_sandboxes ORDER BY id DESC",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!({ "sandboxes": sandboxes })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloneSandboxBody {
    name: String,
    source_stack: String,
    notes: Option<String>,
}

pub async fn clone_sandbox(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(body): Json<CloneSandboxBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let slug = body.name.trim().to_ascii_lowercase();
    let sandbox_stack = format!("lab-{slug}");
    if !stacks::valid_stack_name(&body.source_stack) || !stacks::valid_stack_name(&sandbox_stack) {
        return Err(AppError::BadRequest("sandbox and source stack names must be valid lowercase identifiers".into()));
    }
    let src = stacks::managed_location(&state, &body.source_stack);
    let src_yaml = tokio::fs::read_to_string(&src.file)
        .await
        .map_err(|_| AppError::BadRequest(format!("source stack `{}` compose file not found", body.source_stack)))?;

    // Rewrite container names & strip host port bindings so the disposable sandbox never collides with production.
    let mut doc = compose::parse(&src_yaml).map_err(AppError::BadRequest)?;
    compose::scope_container_names(&mut doc, &sandbox_stack);
    if let Some(svcs) = doc.get_mut("services").and_then(yaml_serde::Value::as_mapping_mut) {
        for (_, svc) in svcs.iter_mut() {
            if let Some(map) = svc.as_mapping_mut() {
                map.remove(yaml_serde::Value::String("ports".into()));
            }
        }
    }
    let sandbox_yaml = compose::to_yaml(&doc).map_err(AppError::BadRequest)?;
    let dst = stacks::managed_location(&state, &sandbox_stack);
    stacks::write_compose(&dst, &sandbox_yaml).await?;

    let res = sqlx::query(
        "INSERT INTO lab_sandboxes (name, source_stack, sandbox_stack, status, notes, created_by, created_at)
         VALUES (?, ?, ?, 'created', ?, ?, ?)",
    )
    .bind(&slug)
    .bind(&body.source_stack)
    .bind(&sandbox_stack)
    .bind(body.notes.as_deref().filter(|s| !s.is_empty()))
    .bind(&user.username)
    .bind(db::now())
    .execute(&state.db)
    .await
    .map_err(|_| AppError::Conflict(format!("lab sandbox `{slug}` already exists")))?;

    db::audit(&state.db, Some(&user.username), "lab.sandbox_cloned", Some(&sandbox_stack), Some(addr.ip())).await;
    Ok(Json(json!({ "id": res.last_insert_rowid(), "sandboxStack": sandbox_stack })))
}

pub async fn promote_sandbox(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    UrlPath(id): UrlPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT source_stack, sandbox_stack FROM lab_sandboxes WHERE id = ?")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
    let Some((source_stack, sandbox_stack)) = row else {
        return Err(AppError::NotFound);
    };
    let sandbox_loc = stacks::managed_location(&state, &sandbox_stack);
    let source_loc = stacks::managed_location(&state, &source_stack);
    let sb_yaml = tokio::fs::read_to_string(&sandbox_loc.file)
        .await
        .map_err(|_| AppError::NotFound)?;

    // Save previous production compose to stack_revisions for 1-click rollback.
    if let Ok(prev) = tokio::fs::read_to_string(&source_loc.file).await {
        let _ = sqlx::query(
            "INSERT INTO stack_revisions (stack_name, compose, env_text, note, created_by, created_at)
             VALUES (?, ?, '', ?, ?, ?)",
        )
        .bind(&source_stack)
        .bind(&prev)
        .bind(format!("Before Lab promote from {sandbox_stack}"))
        .bind(&user.username)
        .bind(db::now())
        .execute(&state.db)
        .await;
    }

    stacks::write_compose(&source_loc, &sb_yaml).await?;
    sqlx::query("UPDATE lab_sandboxes SET status = 'promoted' WHERE id = ?")
        .bind(id)
        .execute(&state.db)
        .await?;
    db::audit(&state.db, Some(&user.username), "lab.sandbox_promoted", Some(&format!("{sandbox_stack} -> {source_stack}")), Some(addr.ip())).await;
    Ok(Json(json!({ "promoted": true, "target": source_stack })))
}

pub async fn delete_sandbox(
    State(state): State<AppState>,
    user: AuthUser,
    UrlPath(id): UrlPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let row: Option<(String,)> = sqlx::query_as("SELECT sandbox_stack FROM lab_sandboxes WHERE id = ?")
        .bind(id)
        .fetch_optional(&state.db)
        .await?;
    let Some((sandbox_stack,)) = row else {
        return Err(AppError::NotFound);
    };
    let loc = stacks::managed_location(&state, &sandbox_stack);
    let _ = tokio::fs::remove_dir_all(&loc.dir).await;
    sqlx::query("DELETE FROM lab_sandboxes WHERE id = ?").bind(id).execute(&state.db).await?;
    Ok(Json(json!({ "deleted": true })))
}

/// Honest probe of optional Local AI runtime (never fakes models or endpoints).
pub async fn local_ai_status(State(state): State<AppState>, _user: AuthUser) -> ApiResult<Json<Value>> {
    let sysext_installed = Path::new("/var/lib/extensions/feather-ai.raw").exists();
    let ollama_resp = state
        .http
        .get("http://127.0.0.1:11434/api/tags")
        .timeout(Duration::from_millis(800))
        .send()
        .await;

    let (runtime_reachable, models) = match ollama_resp {
        Ok(r) if r.status().is_success() => {
            let text = r.text().await.unwrap_or_default();
            let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            let names: Vec<String> = v
                .get("models")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|m| m.get("name").and_then(Value::as_str).map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            (true, names)
        }
        _ => (false, Vec::new()),
    };

    Ok(Json(json!({
        "sysextInstalled": sysext_installed,
        "runtimeReachable": runtime_reachable,
        "endpoint": "http://127.0.0.1:11434",
        "models": models,
        "note": if runtime_reachable {
            "Local Ollama-compatible runtime detected on loopback."
        } else {
            "Optional Local AI runtime is not running. Enable the `feather-ai` sysext or deploy Ollama from the App Store."
        },
    })))
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn peer_checks_and_failed_transfers_preserve_last_success() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        sqlx::raw_sql("INSERT INTO mesh_peers(id,name,address,fingerprint,created_at) VALUES (1,'test','https://test.local','test',1);
            INSERT INTO ha_replications(id,name,peer_id,source_path,target_path,created_at) VALUES(1,'test',1,'/DATA/test','repo',1)")
            .execute(&pool).await.unwrap();
        save_replication_result(&pool, 1, None, 100).await.unwrap();
        record_peer_check(&pool, 1, true, "running", "online").await.unwrap();
        save_replication_result(&pool, 1, Some("transfer failed"), 200).await.unwrap();
        let (last_sync, last_seen, status): (i64, Option<i64>, String) = sqlx::query_as(
            "SELECT last_sync_at,last_seen_at,last_status FROM ha_replications WHERE id=1")
            .fetch_one(&pool).await.unwrap();
        assert_eq!(last_sync, 100);
        assert!(last_seen.is_some());
        assert_eq!(status,"failed");
    }


    use super::*;

    #[test]
    fn maintenance_window_handles_overnight_and_daytime() {
        assert!(in_maintenance_window(2, 2, 5));
        assert!(in_maintenance_window(4, 2, 5));
        assert!(!in_maintenance_window(5, 2, 5));
        assert!(in_maintenance_window(23, 22, 4));
        assert!(in_maintenance_window(1, 22, 4));
        assert!(!in_maintenance_window(12, 22, 4));
    }
}
