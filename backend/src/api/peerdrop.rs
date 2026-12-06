//! PeerDrop: send files between your own paired devices (Windows, Android)
//! through the server. Works anywhere the device can reach Feather — on the
//! home network or over the remote HTTPS address — without a VPN.
//!
//! A transfer is stored in `<data_dir>/peerdrop/<id>` until the receiving
//! device downloads and acknowledges it. Undelivered files expire after 7 days.
//! Sending to `server` saves the file straight into `/DATA/Inbox`.

use axum::{
    Json,
    body::{Body, Bytes},
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, header},
    response::Response,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    state::AppState,
};

/// Files waiting longer than this are deleted.
const EXPIRE_SECS: i64 = 7 * 24 * 3600;
/// A device counts as online if it used its token within this window.
const ONLINE_SECS: i64 = 180;

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct PeerDevice {
    pub id: i64,
    pub device_name: String,
    pub platform: String,
    pub last_seen_at: Option<i64>,
    #[sqlx(skip)]
    pub online: bool,
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Transfer {
    pub id: i64,
    pub from_name: String,
    pub to_device: i64,
    pub to_name: String,
    pub file_name: String,
    pub size: i64,
    pub created_at: i64,
    pub delivered_at: Option<i64>,
}

fn store_dir(state: &AppState) -> std::path::PathBuf {
    state.cfg.data_dir.join("peerdrop")
}

/// The companion device behind the caller's API token, if any.
async fn caller_device(state: &AppState, user: &AuthUser) -> ApiResult<Option<(i64, String)>> {
    let Some(token_id) = user.token_id else { return Ok(None) };
    Ok(sqlx::query_as("SELECT id, device_name FROM companion_devices WHERE api_token_id = ? AND user_id = ?")
        .bind(token_id)
        .bind(user.id)
        .fetch_optional(&state.db)
        .await?)
}

async fn prune(state: &AppState) {
    let cutoff = db::now() - EXPIRE_SECS;
    let old: Vec<(i64,)> = sqlx::query_as("SELECT id FROM peerdrop_transfers WHERE delivered_at IS NULL AND created_at < ?")
        .bind(cutoff)
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();
    for (id,) in old {
        let _ = tokio::fs::remove_file(store_dir(state).join(id.to_string())).await;
        let _ = sqlx::query("DELETE FROM peerdrop_transfers WHERE id = ?").bind(id).execute(&state.db).await;
    }
    let _ = sqlx::query("DELETE FROM peerdrop_transfers WHERE delivered_at IS NOT NULL AND delivered_at < ?")
        .bind(cutoff)
        .execute(&state.db)
        .await;
}

/// `GET /api/peerdrop/devices` — your other devices you can send to, plus the server.
pub async fn devices(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Value>> {
    user.require_scope("files")?;
    let me = caller_device(&state, &user).await?;
    let mut list: Vec<PeerDevice> = sqlx::query_as(
        "SELECT d.id, d.device_name, d.platform, t.last_used_at AS last_seen_at
         FROM companion_devices d JOIN api_tokens t ON t.id = d.api_token_id
         WHERE d.user_id = ? AND t.revoked = 0
         ORDER BY t.last_used_at DESC",
    )
    .bind(user.id)
    .fetch_all(&state.db)
    .await?;
    let now = db::now();
    list.retain(|d| Some(d.id) != me.as_ref().map(|m| m.0));
    for d in &mut list {
        d.online = d.last_seen_at.is_some_and(|t| now - t <= ONLINE_SECS);
    }
    Ok(Json(json!({
        "me": me.map(|(id, name)| json!({ "id": id, "name": name })),
        "devices": list,
    })))
}

#[derive(Deserialize)]
pub struct SendQuery {
    /// A device id from `/peerdrop/devices`, or `server` for /DATA/Inbox.
    to: String,
}

fn safe_name(headers: &HeaderMap) -> ApiResult<String> {
    let raw = headers.get("x-filename").and_then(|v| v.to_str().ok()).unwrap_or("").trim();
    // Clients percent-encode non-ASCII names.
    let decoded = percent_decode(raw);
    let name: String = decoded.chars().filter(|c| !matches!(c, '/' | '\\' | '\0') && !c.is_control()).take(180).collect();
    if name.is_empty() || name == "." || name == ".." {
        return Err(AppError::BadRequest("missing or invalid X-Filename".into()));
    }
    Ok(name)
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `POST /api/peerdrop/send?to=` — body is the file, `X-Filename` its name.
pub async fn send(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<SendQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    user.require_scope("files")?;
    let name = safe_name(&headers)?;
    let me = caller_device(&state, &user).await?;
    let from_name = me.as_ref().map(|m| m.1.clone()).unwrap_or_else(|| format!("{} (web)", user.username));

    if q.to == "server" {
        let root = std::fs::canonicalize(&state.cfg.files_root)
            .map_err(|_| AppError::Unavailable(format!("{} does not exist", state.cfg.files_root.display())))?;
        let inbox = root.join("Inbox");
        tokio::fs::create_dir_all(&inbox).await?;
        let mut dest = inbox.join(&name);
        if dest.exists() {
            dest = inbox.join(format!("{}_{name}", db::now()));
        }
        tokio::fs::write(&dest, &body).await?;
        db::audit(&state.db, Some(&user.username), "peerdrop.to_server", Some(&name), None).await;
        return Ok(Json(json!({ "delivered": true, "path": format!("/Inbox/{}", dest.file_name().and_then(|n| n.to_str()).unwrap_or(&name)) })));
    }

    let to: i64 = q.to.parse().map_err(|_| AppError::BadRequest("unknown device".into()))?;
    let target: Option<(i64,)> = sqlx::query_as("SELECT id FROM companion_devices WHERE id = ? AND user_id = ?")
        .bind(to)
        .bind(user.id)
        .fetch_optional(&state.db)
        .await?;
    if target.is_none() {
        return Err(AppError::NotFound);
    }
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO peerdrop_transfers (user_id, from_device, from_name, to_device, file_name, size, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(user.id)
    .bind(me.as_ref().map(|m| m.0))
    .bind(&from_name)
    .bind(to)
    .bind(&name)
    .bind(body.len() as i64)
    .bind(db::now())
    .fetch_one(&state.db)
    .await?;
    let dir = store_dir(&state);
    tokio::fs::create_dir_all(&dir).await?;
    if let Err(err) = tokio::fs::write(dir.join(id.to_string()), &body).await {
        let _ = sqlx::query("DELETE FROM peerdrop_transfers WHERE id = ?").bind(id).execute(&state.db).await;
        return Err(err.into());
    }
    prune(&state).await;
    Ok(Json(json!({ "id": id, "delivered": false })))
}

/// `GET /api/peerdrop/inbox` — files waiting for this device.
pub async fn inbox(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<Transfer>>> {
    user.require_scope("files")?;
    let Some((me, _)) = caller_device(&state, &user).await? else {
        return Ok(Json(vec![]));
    };
    Ok(Json(
        sqlx::query_as(
            "SELECT p.id, p.from_name, p.to_device, d.device_name AS to_name, p.file_name, p.size, p.created_at, p.delivered_at
             FROM peerdrop_transfers p JOIN companion_devices d ON d.id = p.to_device
             WHERE p.to_device = ? AND p.delivered_at IS NULL ORDER BY p.created_at",
        )
        .bind(me)
        .fetch_all(&state.db)
        .await?,
    ))
}

/// `GET /api/peerdrop/recent` — the last transfers you sent or received.
pub async fn recent(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<Transfer>>> {
    user.require_scope("files")?;
    Ok(Json(
        sqlx::query_as(
            "SELECT p.id, p.from_name, p.to_device, d.device_name AS to_name, p.file_name, p.size, p.created_at, p.delivered_at
             FROM peerdrop_transfers p JOIN companion_devices d ON d.id = p.to_device
             WHERE p.user_id = ? ORDER BY p.created_at DESC LIMIT 30",
        )
        .bind(user.id)
        .fetch_all(&state.db)
        .await?,
    ))
}

async fn owned_pending(state: &AppState, user: &AuthUser, id: i64) -> ApiResult<(i64, String)> {
    let Some((me, _)) = caller_device(state, user).await? else {
        return Err(AppError::Forbidden("only a paired device can receive PeerDrop files".into()));
    };
    let row: Option<(i64, String)> =
        sqlx::query_as("SELECT id, file_name FROM peerdrop_transfers WHERE id = ? AND to_device = ? AND delivered_at IS NULL")
            .bind(id)
            .bind(me)
            .fetch_optional(&state.db)
            .await?;
    row.ok_or(AppError::NotFound)
}

/// `GET /api/peerdrop/files/{id}` — download a file sent to this device.
pub async fn download(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> ApiResult<Response> {
    user.require_scope("files")?;
    let (id, name) = owned_pending(&state, &user, id).await?;
    let bytes = tokio::fs::read(store_dir(&state).join(id.to_string())).await.map_err(|_| AppError::NotFound)?;
    let mut response = Response::new(Body::from(bytes));
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"));
    let encoded: String = name
        .bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect();
    if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename*=UTF-8''{encoded}")) {
        headers.insert(header::CONTENT_DISPOSITION, v);
    }
    if let Ok(v) = HeaderValue::from_str(&encoded) {
        headers.insert("x-filename", v);
    }
    Ok(response)
}

/// `POST /api/peerdrop/files/{id}/ack` — the device saved the file; delete the server copy.
pub async fn ack(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    user.require_scope("files")?;
    let (id, _) = owned_pending(&state, &user, id).await?;
    sqlx::query("UPDATE peerdrop_transfers SET delivered_at = ? WHERE id = ?")
        .bind(db::now())
        .bind(id)
        .execute(&state.db)
        .await?;
    let _ = tokio::fs::remove_file(store_dir(&state).join(id.to_string())).await;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_names() {
        assert_eq!(percent_decode("IMG%20001.HEIC"), "IMG 001.HEIC");
        assert_eq!(percent_decode("caf%C3%A9.txt"), "café.txt");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("a%zzb"), "a%zzb");
    }
}
