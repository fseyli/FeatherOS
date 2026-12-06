//! Gallery share links: a public page for an album or a selection, with an
//! optional password, expiry, download permission and location removal.
//!
//! Only a SHA-256 of each link token is stored. After a password is entered
//! the visitor gets a 12-hour key (also stored hashed). Ten wrong passwords
//! lock the link for 15 minutes.

use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Query, Request, State},
    http::{HeaderValue, StatusCode, header},
    response::Response,
    routing::{get, post},
};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{FromRow, QueryBuilder, Sqlite};
use futures_util::StreamExt;

use super::{
    files,
    gallery::{self, Filters},
};
use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    media::{edit, indexer, thumbs},
    state::AppState,
};

const KEY_LIFETIME: i64 = 12 * 3600;
const MAX_FAILED: i64 = 10;
const LOCK_SECS: i64 = 15 * 60;

pub fn owner_router() -> Router<AppState> {
    Router::new().route("/", get(list).post(create)).route("/{id}", axum::routing::delete(revoke))
}

pub fn public_router() -> Router<AppState> {
    Router::new().route("/{token}", get(open)).route("/{token}/unlock", post(unlock)).route("/{token}/items/{id}/{what}", get(item_asset))
}

fn sha(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

fn random_token() -> String {
    let mut raw = [0u8; 24];
    OsRng.fill_bytes(&mut raw);
    hex::encode(raw)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewShare {
    title: String,
    album_id: Option<i64>,
    #[serde(default)]
    item_ids: Vec<i64>,
    password: Option<String>,
    expires_at: Option<i64>,
    #[serde(default = "yes")]
    allow_download: bool,
    #[serde(default = "yes")]
    strip_location: bool,
}

fn yes() -> bool {
    true
}

async fn create(user: AuthUser, State(state): State<AppState>, Json(input): Json<NewShare>) -> ApiResult<(StatusCode, Json<Value>)> {
    user.require_scope("read")?;
    let title = input.title.trim();
    if title.is_empty() || title.chars().count() > 120 || title.chars().any(char::is_control) {
        return Err(AppError::BadRequest("the link needs a title of 1 to 120 characters".into()));
    }
    if input.expires_at.is_some_and(|t| t <= db::now()) {
        return Err(AppError::BadRequest("the expiry must be in the future".into()));
    }
    match (input.album_id, input.item_ids.is_empty()) {
        (Some(_), true) | (None, false) => {}
        _ => return Err(AppError::BadRequest("share either an album or a selection of items".into())),
    }
    if input.item_ids.len() > gallery::MAX_BULK {
        return Err(AppError::BadRequest(format!("share at most {} items in one link", gallery::MAX_BULK)));
    }
    if let Some(album) = input.album_id {
        // Only the album owner may publish it.
        let owner: i64 = sqlx::query_scalar("SELECT owner_id FROM media_albums WHERE id = ?").bind(album).fetch_optional(&state.db).await?.ok_or(AppError::NotFound)?;
        if owner != user.id {
            return Err(AppError::Forbidden("only the album owner can create a public link".into()));
        }
    }
    let visible = format!("SELECT i.id FROM media_items i JOIN media_libraries l ON l.id = i.library_id WHERE i.id = ? AND i.trash_id IS NULL AND {}", gallery::VISIBLE);
    for id in &input.item_ids {
        sqlx::query_scalar::<_, i64>(&visible).bind(id).bind(user.id).bind(user.id).bind(user.id).fetch_optional(&state.db).await?.ok_or(AppError::NotFound)?;
    }
    let password_hash = match input.password.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) if p.len() < 6 || p.len() > 256 => return Err(AppError::BadRequest("a link password needs 6 to 256 characters".into())),
        Some(p) => Some(crate::auth::hash_password(p.to_owned()).await.map_err(AppError::Internal)?),
        None => None,
    };
    let token = random_token();
    let mut tx = state.db.begin().await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO media_shares (token_hash, owner_id, title, album_id, password_hash, expires_at, allow_download, strip_location, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(sha(&token))
    .bind(user.id)
    .bind(title)
    .bind(input.album_id)
    .bind(&password_hash)
    .bind(input.expires_at)
    .bind(input.allow_download)
    .bind(input.strip_location)
    .bind(db::now())
    .fetch_one(&mut *tx)
    .await?;
    for (n, item) in input.item_ids.iter().enumerate() {
        sqlx::query("INSERT OR IGNORE INTO media_share_items (share_id, item_id, position) VALUES (?, ?, ?)").bind(id).bind(item).bind(n as i64).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    db::audit(&state.db, Some(&user.username), "gallery.share_created", Some(title), None).await;
    // The token is shown once; only its hash is kept.
    Ok((StatusCode::CREATED, Json(json!({ "id": id, "token": token, "path": format!("#/s/{token}") }))))
}

#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
struct ShareRow {
    id: i64,
    title: String,
    album_id: Option<i64>,
    item_count: i64,
    has_password: bool,
    expires_at: Option<i64>,
    allow_download: bool,
    strip_location: bool,
    created_at: i64,
    revoked_at: Option<i64>,
    views: i64,
    last_viewed_at: Option<i64>,
}

async fn list(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Vec<ShareRow>>> {
    user.require_scope("read")?;
    Ok(Json(
        sqlx::query_as(
            "SELECT s.id, s.title, s.album_id, (SELECT count(*) FROM media_share_items WHERE share_id = s.id) AS item_count,
                s.password_hash IS NOT NULL AS has_password, s.expires_at, s.allow_download, s.strip_location, s.created_at, s.revoked_at,
                s.views, s.last_viewed_at
             FROM media_shares s WHERE s.owner_id = ? ORDER BY s.revoked_at IS NOT NULL, s.created_at DESC",
        )
        .bind(user.id)
        .fetch_all(&state.db)
        .await?,
    ))
}

async fn revoke(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<StatusCode> {
    user.require_scope("read")?;
    let done = sqlx::query("UPDATE media_shares SET revoked_at = ? WHERE id = ? AND owner_id = ? AND revoked_at IS NULL").bind(db::now()).bind(id).bind(user.id).execute(&state.db).await?;
    if done.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    sqlx::query("DELETE FROM media_share_keys WHERE share_id = ?").bind(id).execute(&state.db).await?;
    db::audit(&state.db, Some(&user.username), "gallery.share_revoked", Some(&id.to_string()), None).await;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Public side
// ---------------------------------------------------------------------------

#[derive(FromRow)]
struct Share {
    id: i64,
    owner_id: i64,
    title: String,
    album_id: Option<i64>,
    password_hash: Option<String>,
    expires_at: Option<i64>,
    allow_download: bool,
    strip_location: bool,
    locked_until: Option<i64>,
}

async fn find(state: &AppState, token: &str) -> ApiResult<Share> {
    if token.len() != 48 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::NotFound);
    }
    let share: Share = sqlx::query_as(
        "SELECT id, owner_id, title, album_id, password_hash, expires_at, allow_download, strip_location, locked_until
         FROM media_shares WHERE token_hash = ? AND revoked_at IS NULL",
    )
    .bind(sha(token))
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NotFound)?;
    if share.expires_at.is_some_and(|t| t <= db::now()) {
        return Err(AppError::NotFound);
    }
    Ok(share)
}

#[derive(Deserialize)]
struct KeyQuery {
    key: Option<String>,
}

async fn require_key(state: &AppState, share: &Share, key: Option<&str>) -> ApiResult<()> {
    if share.password_hash.is_none() {
        return Ok(());
    }
    let key = key.ok_or(AppError::Unauthorized)?;
    let ok: Option<i64> = sqlx::query_scalar("SELECT share_id FROM media_share_keys WHERE key_hash = ? AND share_id = ? AND expires_at > ?")
        .bind(sha(key))
        .bind(share.id)
        .bind(db::now())
        .fetch_optional(&state.db)
        .await?;
    ok.map(|_| ()).ok_or(AppError::Unauthorized)
}

/// The owner's identity, used to list the album as the owner sees it.
async fn owner(state: &AppState, share: &Share) -> ApiResult<AuthUser> {
    let (username, role): (String, String) = sqlx::query_as("SELECT username, role FROM users WHERE id = ?").bind(share.owner_id).fetch_optional(&state.db).await?.ok_or(AppError::NotFound)?;
    Ok(AuthUser { id: share.owner_id, username, role, totp_enabled: false, session_id: None, token_scopes: None, token_id: None })
}

#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
struct PublicItem {
    id: i64,
    name: String,
    media_type: String,
    width: Option<i64>,
    height: Option<i64>,
    duration: Option<f64>,
    taken_at: Option<i64>,
    thumb: Option<i64>,
    place: Option<String>,
}

/// Items in the share, in order. With `only`, just that item (for access checks).
async fn items(state: &AppState, share: &Share, only: Option<i64>) -> ApiResult<Vec<PublicItem>> {
    let owner = owner(state, share).await?;
    let mut sql = QueryBuilder::<Sqlite>::new(
        "SELECT i.id, i.name, i.media_type, i.width, i.height, i.duration, COALESCE(i.taken_at, i.modified) AS taken_at,
            NULLIF(i.thumb_version, 0) AS thumb, i.place
         FROM media_items i JOIN media_libraries l ON l.id = i.library_id LEFT JOIN media_state s ON s.item_id = i.id AND s.user_id = ",
    );
    sql.push_bind(owner.id).push(" WHERE ");
    let filters = Filters { album: share.album_id, view: Some("shared".into()), ..Filters::default() };
    gallery::push_filters_public(state, &mut sql, &owner, &filters).await?;
    if share.album_id.is_none() {
        sql.push(" AND i.id IN (SELECT item_id FROM media_share_items WHERE share_id = ").push_bind(share.id).push(")");
    }
    if let Some(id) = only {
        sql.push(" AND i.id = ").push_bind(id);
    }
    if share.album_id.is_none() {
        sql.push(" ORDER BY (SELECT position FROM media_share_items WHERE share_id = ").push_bind(share.id).push(" AND item_id = i.id)");
    } else {
        sql.push(" ORDER BY COALESCE(i.taken_at, i.modified) DESC, i.id DESC");
    }
    sql.push(" LIMIT 5000");
    let mut rows: Vec<PublicItem> = sql.build_query_as().fetch_all(&state.db).await?;
    if share.strip_location {
        for r in &mut rows {
            r.place = None;
        }
    }
    Ok(rows)
}

async fn open(State(state): State<AppState>, headers: axum::http::HeaderMap, Path(token): Path<String>, Query(q): Query<KeyQuery>) -> ApiResult<Response> {
    let share = find(&state, &token).await?;
    if require_key(&state, &share, q.key.as_deref()).await.is_err() {
        let mut response = Response::new(Body::from(json!({ "title": share.title, "passwordRequired": true }).to_string()));
        *response.status_mut() = StatusCode::UNAUTHORIZED;
        response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
        return Ok(response);
    }
    let list = items(&state, &share, None).await?;
    super::insights::record_receipt(&state, "gallery", share.id, &headers, "open").await;
    sqlx::query("UPDATE media_shares SET views = views + 1, last_viewed_at = ? WHERE id = ?").bind(db::now()).bind(share.id).execute(&state.db).await?;
    let body = json!({
        "title": share.title, "allowDownload": share.allow_download, "expiresAt": share.expires_at,
        "owner": owner(&state, &share).await?.username, "items": list,
    });
    let mut response = Response::new(Body::from(body.to_string()));
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

#[derive(Deserialize)]
struct UnlockBody {
    password: String,
}

async fn unlock(State(state): State<AppState>, Path(token): Path<String>, Json(body): Json<UnlockBody>) -> ApiResult<Json<Value>> {
    let share = find(&state, &token).await?;
    let Some(hash) = share.password_hash.clone() else {
        return Ok(Json(json!({ "key": null })));
    };
    let now = db::now();
    if let Some(until) = share.locked_until.filter(|u| *u > now) {
        return Err(AppError::TooManyRequests((until - now) as u64));
    }
    let ok = body.password.len() <= 256 && crate::auth::verify_password(body.password, hash).await.map_err(AppError::Internal)?;
    if !ok {
        let failed: i64 = sqlx::query_scalar("UPDATE media_shares SET failed_unlocks = failed_unlocks + 1 WHERE id = ? RETURNING failed_unlocks").bind(share.id).fetch_one(&state.db).await?;
        if failed >= MAX_FAILED {
            sqlx::query("UPDATE media_shares SET failed_unlocks = 0, locked_until = ? WHERE id = ?").bind(now + LOCK_SECS).bind(share.id).execute(&state.db).await?;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        return Err(AppError::Unauthorized);
    }
    let key = random_token();
    sqlx::query("UPDATE media_shares SET failed_unlocks = 0, locked_until = NULL WHERE id = ?").bind(share.id).execute(&state.db).await?;
    sqlx::query("DELETE FROM media_share_keys WHERE expires_at <= ?").bind(now).execute(&state.db).await?;
    sqlx::query("INSERT INTO media_share_keys (key_hash, share_id, expires_at) VALUES (?, ?, ?)").bind(sha(&key)).bind(share.id).bind(now + KEY_LIFETIME).execute(&state.db).await?;
    Ok(Json(json!({ "key": key })))
}

async fn item_asset(State(state): State<AppState>, Path((token, id, what)): Path<(String, i64, String)>, Query(q): Query<KeyQuery>, request: Request) -> ApiResult<Response> {
    let share = find(&state, &token).await?;
    require_key(&state, &share, q.key.as_deref()).await?;
    let item = items(&state, &share, Some(id)).await?.into_iter().next().ok_or(AppError::NotFound)?;
    match what.as_str() {
        "thumb" | "preview" => {
            let size = if what == "thumb" { thumbs::Size::Thumb } else { thumbs::Size::Preview };
            let version = item.thumb.ok_or(AppError::NotFound)?;
            let mut response = files::serve_file(thumbs::path(&state.media.cache_dir, id, version, size), true, request).await?;
            response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=3600"));
            response.headers_mut().remove(header::CONTENT_DISPOSITION);
            Ok(response)
        }
        "file" | "video" => {
            if what == "file" && !share.allow_download {
                return Err(AppError::Forbidden("downloads are turned off for this link".into()));
            }
            if what == "video" && item.media_type != "video" {
                return Err(AppError::NotFound);
            }
            let (root, rel): (String, String) =
                sqlx::query_as("SELECT l.path, i.relative_path FROM media_items i JOIN media_libraries l ON l.id = i.library_id WHERE i.id = ?").bind(id).fetch_one(&state.db).await?;
            let virtual_path = format!("{}/{rel}", root.trim_end_matches('/'));
            let resolver = state.clone();
            let path = tokio::task::spawn_blocking(move || indexer::resolve_visible(&resolver, &virtual_path)).await.map_err(|e| AppError::Internal(e.into()))??;
            if !share.strip_location {
                let mut response = files::serve_file(path, what == "video", request).await?;
                response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
                return Ok(response);
            }
            if item.media_type == "video" {
                return remux_without_metadata(&state, path).await;
            }
            let is_jpeg = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg"));
            if !is_jpeg || std::fs::metadata(&path).map(|m| m.len()).unwrap_or(u64::MAX) > 64 * 1024 * 1024 {
                return Err(AppError::Forbidden("this format cannot be downloaded with its location removed; save the preview instead".into()));
            }
            let bytes = tokio::fs::read(&path).await?;
            let clean = edit::strip_jpeg_metadata(&bytes).ok_or_else(|| AppError::BadRequest("this JPEG could not be read".into()))?;
            let mut response = Response::new(Body::from(clean));
            let h = response.headers_mut();
            h.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
            h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
            let ascii: String = item.name.chars().map(|c| if c.is_ascii_alphanumeric() || "._- ()".contains(c) { c } else { '_' }).collect();
            if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{ascii}\"")) {
                h.insert(header::CONTENT_DISPOSITION, v);
            }
            Ok(response)
        }
        _ => Err(AppError::NotFound),
    }
}

/// Copies the video and audio streams into a new MP4 without container
/// metadata (where phones keep GPS). No re-encoding.
async fn remux_without_metadata(state: &AppState, path: std::path::PathBuf) -> ApiResult<Response> {
    let slot = state.media_transcode.clone().try_acquire_owned().map_err(|_| AppError::Unavailable("the server is busy converting other videos".into()))?;
    let mut child = tokio::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-protocol_whitelist", "file,pipe", "-i"])
        .arg(&path)
        .args(["-map", "0:v:0?", "-map", "0:a:0?", "-map_metadata", "-1", "-map_chapters", "-1", "-c", "copy", "-movflags", "frag_keyframe+empty_moov+default_base_moof", "-f", "mp4", "pipe:1"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| AppError::Unavailable("FFmpeg is needed to share videos without their location".into()))?;
    let stdout = child.stdout.take().ok_or_else(|| AppError::Internal(anyhow::anyhow!("no ffmpeg output")))?;
    let reader = tokio_util::io::ReaderStream::new(stdout);
    let body = futures_util::stream::unfold((reader, child, slot), |(mut reader, child, slot)| async move { reader.next().await.map(|chunk| (chunk, (reader, child, slot))) });
    let mut response = Response::new(Body::from_stream(body));
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("video/mp4"));
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    Ok(response)
}
