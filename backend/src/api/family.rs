//! Phone and PC working together: the lost-phone panel, a shared clipboard
//! and handoff (move what you're doing to another device).

use std::net::IpAddr;

use axum::{
    Json,
    extract::{Path, State},
    http::HeaderMap,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    state::AppState,
};

use super::security::{setting_get, setting_set};

/// The caller's device name (or "Web browser" for a signed-in browser).
async fn device_name(state: &AppState, user: &AuthUser) -> String {
    match user.token_id {
        Some(t) => sqlx::query_scalar::<_, String>("SELECT device_name FROM companion_devices WHERE api_token_id = ?")
            .bind(t)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| "API token".into()),
        None => "Web browser".into(),
    }
}

/// "home" for private/LAN addresses, "internet" otherwise.
fn route_of(ip: &str) -> Option<&'static str> {
    let ip: IpAddr = ip.parse().ok()?;
    let private = match ip {
        IpAddr::V4(v) => v.is_private() || v.is_loopback() || v.is_link_local(),
        IpAddr::V6(v) => v.is_loopback() || (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80,
    };
    // Tailscale (100.64.0.0/10) is "remote" too.
    Some(if private { "home" } else { "internet" })
}

fn device_id_for(name: &str) -> String {
    let s: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    let s = s.trim_matches('-').chars().take(48).collect::<String>();
    if s.is_empty() { "android-device".into() } else { s }
}

// ---------------------------------------------------------------------------
// Lost phone
// ---------------------------------------------------------------------------

/// token id, name, platform, last seen, last IP, lost at, wiped at
type DeviceInfo = (i64, String, String, Option<i64>, Option<String>, Option<i64>, Option<i64>);
type DeviceRow = (i64, i64, String, String, Option<i64>, Option<String>, Option<i64>, Option<i64>);

async fn owned_device(state: &AppState, user: &AuthUser, id: i64) -> ApiResult<DeviceInfo> {
    let row: Option<DeviceRow> = sqlx::query_as(
        "SELECT d.user_id, d.api_token_id, d.device_name, d.platform, COALESCE(t.last_used_at, d.last_seen_at), d.last_ip, d.lost_at, d.wiped_at
         FROM companion_devices d JOIN api_tokens t ON t.id = d.api_token_id WHERE d.id = ?",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    let Some((owner, token_id, name, platform, seen, ip, lost, wiped)) = row else { return Err(AppError::NotFound) };
    if owner != user.id && user.role != "admin" {
        return Err(AppError::NotFound);
    }
    Ok((token_id, name, platform, seen, ip, lost, wiped))
}

/// `GET /api/auth/device-token/{id}/report` — last seen, where from, last backup.
pub async fn device_report(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let (_, name, platform, seen, ip, lost, wiped) = owned_device(&state, &user, id).await?;
    let last_backup: Option<i64> = sqlx::query_scalar("SELECT MAX(synced_at) FROM device_sync_runs WHERE device_id = ?")
        .bind(device_id_for(&name))
        .fetch_one(&state.db)
        .await?;
    Ok(Json(json!({
        "deviceName": name, "platform": platform, "lastSeenAt": seen, "lastIp": ip,
        "route": ip.as_deref().and_then(route_of), "lastBackupAt": last_backup, "lostAt": lost, "wipedAt": wiped,
    })))
}

/// `POST /api/auth/device-token/{id}/lost` — the phone can no longer reach
/// anything; the next time it connects it clears Feather's data on itself.
pub async fn mark_lost(user: AuthUser, State(state): State<AppState>, headers: HeaderMap, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let (token_id, name, ..) = owned_device(&state, &user, id).await?;
    super::approvals::guard(&state, &user, &headers, &format!("Mark {name} as lost")).await?;
    if user.token_id == Some(token_id) {
        return Err(AppError::BadRequest("Use another device to mark this one as lost".into()));
    }
    let mut tx = state.db.begin().await?;
    sqlx::query("UPDATE api_tokens SET scopes = 'lost' WHERE id = ?").bind(token_id).execute(&mut *tx).await?;
    sqlx::query("UPDATE companion_devices SET lost_at = ? WHERE id = ?").bind(db::now()).bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    db::audit(&state.db, Some(&user.username), "device.lost", Some(&name), None).await;
    device_report(user, State(state), Path(id)).await
}

/// `GET /api/v1/device/status` — asked by the phone app; `lost: true` means
/// "clear Feather's data on this phone and sign out".
pub async fn device_status(user: AuthUser) -> ApiResult<Json<Value>> {
    let lost = user.token_scopes.as_ref().is_some_and(|s| s.iter().any(|x| x == "lost"));
    Ok(Json(json!({ "lost": lost })))
}

/// `POST /api/v1/device/wiped` — the phone confirms; its key stops working.
pub async fn device_wiped(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let Some(tid) = user.token_id else { return Err(AppError::BadRequest("Only a device can confirm this".into())) };
    let mut tx = state.db.begin().await?;
    sqlx::query("UPDATE companion_devices SET wiped_at = ? WHERE api_token_id = ?").bind(db::now()).bind(tid).execute(&mut *tx).await?;
    sqlx::query("UPDATE api_tokens SET revoked = 1 WHERE id = ?").bind(tid).execute(&mut *tx).await?;
    tx.commit().await?;
    db::audit(&state.db, Some(&user.username), "device.wiped", None, None).await;
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------------------
// Shared clipboard (off by default; items live 10 minutes on your server)
// ---------------------------------------------------------------------------

const CLIP_TTL: i64 = 600;
const CLIP_MAX: usize = 4 * 1024 * 1024;

async fn clipboard_on(state: &AppState, user_id: i64) -> bool {
    setting_get(&state.db, &format!("clipboard_enabled:{user_id}")).await.ok().flatten().as_deref() == Some("1")
}

/// `GET /api/clipboard` — recent items from your devices (newest first).
pub async fn clipboard_list(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let enabled = clipboard_on(&state, user.id).await;
    let _ = sqlx::query("DELETE FROM clipboard_items WHERE created_at < ?").bind(db::now() - CLIP_TTL).execute(&state.db).await;
    let rows: Vec<(i64, String, String, String, i64)> = if enabled {
        sqlx::query_as("SELECT id, from_device, kind, content, created_at FROM clipboard_items WHERE user_id = ? ORDER BY id DESC LIMIT 10")
            .bind(user.id)
            .fetch_all(&state.db)
            .await?
    } else {
        Vec::new()
    };
    let me = device_name(&state, &user).await;
    Ok(Json(json!({
        "enabled": enabled,
        "me": me,
        "items": rows.into_iter().map(|(id, from, kind, content, at)| json!({ "id": id, "from": from, "kind": kind, "content": content, "createdAt": at })).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
pub struct ClipIn {
    kind: String,
    content: String,
}

/// `POST /api/clipboard` — share what this device copied.
pub async fn clipboard_push(user: AuthUser, State(state): State<AppState>, Json(c): Json<ClipIn>) -> ApiResult<Json<Value>> {
    if !clipboard_on(&state, user.id).await {
        return Err(AppError::Forbidden("Turn on the shared clipboard in Settings first".into()));
    }
    if !matches!(c.kind.as_str(), "text" | "link" | "image") || c.content.is_empty() || c.content.len() > CLIP_MAX {
        return Err(AppError::BadRequest("Send text, a link, or a picture up to 4 MB".into()));
    }
    let from = device_name(&state, &user).await;
    let id: i64 = sqlx::query_scalar("INSERT INTO clipboard_items (user_id, from_device, kind, content, created_at) VALUES (?, ?, ?, ?, ?) RETURNING id")
        .bind(user.id)
        .bind(&from)
        .bind(&c.kind)
        .bind(&c.content)
        .bind(db::now())
        .fetch_one(&state.db)
        .await?;
    Ok(Json(json!({ "id": id })))
}

#[derive(Deserialize)]
pub struct Toggle {
    enabled: bool,
}

/// `PUT /api/clipboard/settings` — turn the shared clipboard on or off.
pub async fn clipboard_settings(user: AuthUser, State(state): State<AppState>, Json(t): Json<Toggle>) -> ApiResult<Json<Value>> {
    setting_set(&state.db, &format!("clipboard_enabled:{}", user.id), if t.enabled { "1" } else { "0" }).await?;
    if !t.enabled {
        sqlx::query("DELETE FROM clipboard_items WHERE user_id = ?").bind(user.id).execute(&state.db).await?;
    }
    Ok(Json(json!({ "enabled": t.enabled })))
}

// ---------------------------------------------------------------------------
// Handoff
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct HandoffIn {
    kind: String,
    payload: Value,
}

/// `PUT /api/handoff` — "continue this on another device".
pub async fn handoff_put(user: AuthUser, State(state): State<AppState>, Json(h): Json<HandoffIn>) -> ApiResult<Json<Value>> {
    if !matches!(h.kind.as_str(), "music" | "movie" | "file") {
        return Err(AppError::BadRequest("Hand off music, a movie or a file".into()));
    }
    let payload = h.payload.to_string();
    if payload.len() > 64 * 1024 {
        return Err(AppError::BadRequest("That's too much to hand off".into()));
    }
    let from = device_name(&state, &user).await;
    sqlx::query("INSERT OR REPLACE INTO handoffs (user_id, from_device, kind, payload, created_at) VALUES (?, ?, ?, ?, ?)")
        .bind(user.id)
        .bind(&from)
        .bind(&h.kind)
        .bind(&payload)
        .bind(db::now())
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

/// `GET /api/handoff` — something another device handed off in the last 5 minutes.
pub async fn handoff_get(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let me = device_name(&state, &user).await;
    let row: Option<(String, String, String, i64)> = sqlx::query_as(
        "SELECT from_device, kind, payload, created_at FROM handoffs WHERE user_id = ? AND created_at >= ?",
    )
    .bind(user.id)
    .bind(db::now() - 300)
    .fetch_optional(&state.db)
    .await?;
    Ok(Json(match row {
        Some((from, kind, payload, at)) if from != me => json!({
            "from": from, "kind": kind, "payload": serde_json::from_str::<Value>(&payload).unwrap_or(Value::Null), "createdAt": at,
        }),
        _ => Value::Null,
    }))
}

/// `DELETE /api/handoff` — taken (or dismissed).
pub async fn handoff_take(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    sqlx::query("DELETE FROM handoffs WHERE user_id = ?").bind(user.id).execute(&state.db).await?;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::{device_id_for, route_of};

    #[test]
    fn routes_and_ids() {
        assert_eq!(route_of("192.168.1.20"), Some("home"));
        assert_eq!(route_of("100.120.7.1"), Some("internet"));
        assert_eq!(route_of("8.8.8.8"), Some("internet"));
        assert_eq!(device_id_for("samsung SM-F971W"), "samsung-sm-f971w");
        assert_eq!(device_id_for("Google sdk_gphone64_x86_64"), "google-sdk_gphone64_x86_64");
    }
}

// ---------------------------------------------------------------------------
// Arrival triggers ("Alex's phone arrived home / left home")
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct Presence {
    home: bool,
}

/// `POST /api/v1/presence` — the phone says whether it's on the home network.
/// On a change, Flow rules with the "presence" trigger run.
pub async fn presence(user: AuthUser, State(state): State<AppState>, Json(p): Json<Presence>) -> ApiResult<Json<Value>> {
    let Some(tid) = user.token_id else { return Err(AppError::BadRequest("Only a device reports this".into())) };
    let name = device_name(&state, &user).await;
    let key = format!("presence:{tid}");
    let before = setting_get(&state.db, &key).await?;
    let now_s = if p.home { "home" } else { "away" };
    if before.as_deref() == Some(now_s) {
        return Ok(Json(json!({ "changed": false })));
    }
    setting_set(&state.db, &key, now_s).await?;
    // The first report only sets the starting point.
    if before.is_none() {
        return Ok(Json(json!({ "changed": false })));
    }
    let when = if p.home { "arrive" } else { "leave" };
    super::pulse::emit_event(&state, "info", "presence", &format!("{name} {}", if p.home { "arrived home" } else { "left home" }), None, 0).await;
    let rules: Vec<(i64, String, String, String, String)> =
        sqlx::query_as("SELECT id, name, trigger_config, action_kind, action_config FROM flow_rules WHERE enabled != 0 AND trigger_kind = 'presence'")
            .fetch_all(&state.db)
            .await?;
    let mut ran = 0;
    for (id, rule, cfg, action, action_cfg) in rules {
        let cfg: Value = serde_json::from_str(&cfg).unwrap_or(Value::Null);
        let want = cfg.get("when").and_then(Value::as_str).unwrap_or("arrive");
        let device_ok = cfg.get("device").and_then(Value::as_str).is_none_or(|d| d.is_empty() || name.to_lowercase().contains(&d.to_lowercase()));
        if want != when || !device_ok {
            continue;
        }
        let outcome = super::automation::execute_action(&state, &rule, &action, &action_cfg).await;
        let (status, output) = match outcome {
            Ok(m) => ("success", m),
            Err(m) => ("failed", m),
        };
        let _ = sqlx::query("UPDATE flow_rules SET last_run_at = ?, last_status = ?, last_output = ? WHERE id = ?")
            .bind(db::now())
            .bind(status)
            .bind(&output)
            .bind(id)
            .execute(&state.db)
            .await;
        ran += 1;
    }
    Ok(Json(json!({ "changed": true, "rulesRun": ran })))
}
