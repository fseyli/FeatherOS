//! Buddy backup: host an encrypted off-site backup for a friend's Feather
//! (and they host yours). This speaks restic's REST protocol, so the friend
//! adds a "Feather peer" backup destination with the address we give them.
//! Their data is encrypted with their own restic key — this server can't
//! read it — and is limited to the space you agreed.

use std::path::{Path as FsPath, PathBuf};

use axum::{
    Json,
    body::Body,
    extract::{Path, Query, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use futures_util::StreamExt;
use rand_core::{OsRng, RngCore};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    state::AppState,
};

const TYPES: [&str; 5] = ["data", "keys", "locks", "snapshots", "index"];

fn repo_dir(state: &AppState, id: i64) -> PathBuf {
    state.cfg.data_dir.join("buddies").join(id.to_string())
}

fn hash_secret(s: &str) -> String {
    hex::encode(Sha256::digest(format!("feather-buddy:{s}").as_bytes()))
}

fn dir_size(p: &FsPath) -> u64 {
    let mut total = 0;
    let mut stack = vec![p.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(e.path()),
                Ok(t) if t.is_file() => total += e.metadata().map(|m| m.len()).unwrap_or(0),
                _ => {}
            }
        }
    }
    total
}

// ---------------------------------------------------------------------------
// Management (owner of this server)
// ---------------------------------------------------------------------------

/// `GET /api/buddies` — the friends you host, with space used.
pub async fn list(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let rows: Vec<(i64, String, i64, i64, Option<i64>)> =
        sqlx::query_as("SELECT id, name, quota_bytes, created_at, last_used_at FROM buddies ORDER BY id").fetch_all(&state.db).await?;
    let mut out = Vec::new();
    for (id, name, quota, created, used_at) in rows {
        let d = repo_dir(&state, id);
        let used = tokio::task::spawn_blocking(move || dir_size(&d)).await.unwrap_or(0);
        out.push(json!({ "id": id, "name": name, "quotaBytes": quota, "usedBytes": used, "createdAt": created, "lastUsedAt": used_at }));
    }
    Ok(Json(json!(out)))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewBuddy {
    name: String,
    quota_gb: i64,
}

/// `POST /api/buddies` — host a friend; returns the secret path part once.
pub async fn create(user: AuthUser, State(state): State<AppState>, headers: HeaderMap, Json(b): Json<NewBuddy>) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    super::approvals::guard(&state, &user, &headers, "Host a buddy backup").await?;
    let name = b.name.trim();
    if name.is_empty() || name.len() > 60 || !(1..=20_000).contains(&b.quota_gb) {
        return Err(AppError::BadRequest("Give a name and a space limit between 1 GB and 20 TB".into()));
    }
    let mut raw = [0u8; 24];
    OsRng.fill_bytes(&mut raw);
    let secret = hex::encode(raw);
    let id: i64 = sqlx::query_scalar("INSERT INTO buddies (name, secret_hash, quota_bytes, created_at) VALUES (?, ?, ?, ?) RETURNING id")
        .bind(name)
        .bind(hash_secret(&secret))
        .bind(b.quota_gb * 1_000_000_000)
        .bind(db::now())
        .fetch_one(&state.db)
        .await?;
    tokio::fs::create_dir_all(repo_dir(&state, id)).await?;
    db::audit(&state.db, Some(&user.username), "buddy.host", Some(name), None).await;
    // restic URL: rest:https://buddy:<secret>@<your remote address>/api/buddy/<id>/
    Ok(Json(json!({ "id": id, "user": "buddy", "secret": secret, "path": format!("/api/buddy/{id}/") })))
}

/// `DELETE /api/buddies/{id}` — stop hosting and delete their (encrypted) copy.
pub async fn remove(user: AuthUser, State(state): State<AppState>, headers: HeaderMap, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    super::approvals::guard(&state, &user, &headers, &format!("Delete buddy backup #{id}")).await?;
    sqlx::query("DELETE FROM buddies WHERE id = ?").bind(id).execute(&state.db).await?;
    let _ = tokio::fs::remove_dir_all(repo_dir(&state, id)).await;
    db::audit(&state.db, Some(&user.username), "buddy.removed", Some(&id.to_string()), None).await;
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------------------
// restic REST protocol (friend's restic talks to this)
// ---------------------------------------------------------------------------

/// Checks HTTP basic auth "buddy:<secret>" for buddy `id`; returns its quota.
async fn authorize(state: &AppState, id: i64, headers: &HeaderMap) -> Result<i64, Box<Response>> {
    let deny = || {
        let mut r = StatusCode::UNAUTHORIZED.into_response();
        r.headers_mut().insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Basic realm=\"feather-buddy\""));
        Box::new(r)
    };
    let Some(b64) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Basic ")) else { return Err(deny()) };
    use base64::Engine;
    let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(b64.trim()) else { return Err(deny()) };
    let creds = String::from_utf8_lossy(&raw);
    let Some((_, secret)) = creds.split_once(':') else { return Err(deny()) };
    let row: Option<(String, i64)> = sqlx::query_as("SELECT secret_hash, quota_bytes FROM buddies WHERE id = ?")
        .bind(id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();
    match row {
        Some((h, quota)) if h == hash_secret(secret) => {
            let _ = sqlx::query("UPDATE buddies SET last_used_at = ? WHERE id = ?").bind(db::now()).bind(id).execute(&state.db).await;
            Ok(quota)
        }
        _ => Err(deny()),
    }
}

fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 128 && n.chars().all(|c| c.is_ascii_alphanumeric())
}

#[derive(Deserialize, Default)]
pub struct CreateQuery {
    #[serde(default)]
    create: Option<String>,
}

/// Everything under `/api/buddy/{id}/…`.
pub async fn rest(State(state): State<AppState>, Path((id, rest)): Path<(i64, String)>, Query(q): Query<CreateQuery>, req: Request) -> Response {
    handle(state, id, rest, q, req).await
}

/// `/api/buddy/{id}/` itself (restic creates the repository here).
pub async fn rest_root(State(state): State<AppState>, Path(id): Path<i64>, Query(q): Query<CreateQuery>, req: Request) -> Response {
    handle(state, id, String::new(), q, req).await
}

async fn handle(state: AppState, id: i64, rest: String, q: CreateQuery, req: Request) -> Response {
    let quota = match authorize(&state, id, req.headers()).await {
        Ok(q) => q,
        Err(r) => return *r,
    };
    let root = repo_dir(&state, id);
    let parts: Vec<&str> = rest.trim_matches('/').split('/').filter(|s| !s.is_empty()).collect();
    let method = req.method().clone();
    let v2 = req.headers().get(header::ACCEPT).and_then(|v| v.to_str().ok()).is_some_and(|a| a.contains("vnd.x.restic.rest.v2"));
    let range = req.headers().get(header::RANGE).cloned();

    match (method.clone(), parts.as_slice()) {
        // Create the repository layout.
        (Method::POST, []) if q.create.as_deref() == Some("true") => {
            for t in TYPES {
                let _ = tokio::fs::create_dir_all(root.join(t)).await;
            }
            StatusCode::OK.into_response()
        }
        (Method::HEAD | Method::GET, ["config"]) => serve(&root.join("config"), method == Method::HEAD, range).await,
        (Method::POST, ["config"]) => store(&root, &root.join("config"), quota, req.into_body()).await,
        (Method::DELETE, ["config"]) => remove_file(&root.join("config")).await,
        (Method::GET, [t]) if TYPES.contains(t) => list_type(&root.join(t), v2).await,
        (Method::HEAD | Method::GET, [t, name]) if TYPES.contains(t) && valid_name(name) => serve(&root.join(t).join(name), method == Method::HEAD, range).await,
        (Method::POST, [t, name]) if TYPES.contains(t) && valid_name(name) => store(&root, &root.join(t).join(name), quota, req.into_body()).await,
        (Method::DELETE, [t, name]) if TYPES.contains(t) && valid_name(name) => remove_file(&root.join(t).join(name)).await,
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn list_type(dir: &FsPath, v2: bool) -> Response {
    let mut items = Vec::new();
    if let Ok(mut rd) = tokio::fs::read_dir(dir).await {
        while let Ok(Some(e)) = rd.next_entry().await {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".part") {
                continue;
            }
            let size = e.metadata().await.map(|m| m.len()).unwrap_or(0);
            items.push((name, size));
        }
    }
    let (body, ctype) = if v2 {
        (json!(items.iter().map(|(n, s)| json!({ "name": n, "size": s })).collect::<Vec<_>>()).to_string(), "application/vnd.x.restic.rest.v2")
    } else {
        (json!(items.iter().map(|(n, _)| n).collect::<Vec<_>>()).to_string(), "application/vnd.x.restic.rest.v1")
    };
    ([(header::CONTENT_TYPE, ctype)], body).into_response()
}

async fn serve(file: &FsPath, head: bool, range: Option<HeaderValue>) -> Response {
    let Ok(meta) = tokio::fs::metadata(file).await else { return StatusCode::NOT_FOUND.into_response() };
    let len = meta.len();
    if head {
        return ([(header::CONTENT_LENGTH, len.to_string())], Body::empty()).into_response();
    }
    let Ok(bytes) = tokio::fs::read(file).await else { return StatusCode::NOT_FOUND.into_response() };
    // restic asks for byte ranges of pack files: "bytes=start-end".
    if let Some(r) = range.and_then(|r| r.to_str().ok().map(str::to_string))
        && let Some(spec) = r.strip_prefix("bytes=")
        && let Some((a, b)) = spec.split_once('-')
    {
        let start: u64 = a.parse().unwrap_or(0);
        let end: u64 = if b.is_empty() { len.saturating_sub(1) } else { b.parse().unwrap_or(len.saturating_sub(1)).min(len.saturating_sub(1)) };
        if start >= len || start > end {
            return StatusCode::RANGE_NOT_SATISFIABLE.into_response();
        }
        let slice = bytes[start as usize..=end as usize].to_vec();
        return (
            StatusCode::PARTIAL_CONTENT,
            [(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}")), (header::CONTENT_TYPE, "application/octet-stream".into())],
            slice,
        )
            .into_response();
    }
    ([(header::CONTENT_TYPE, "application/octet-stream")], bytes).into_response()
}

async fn store(root: &FsPath, file: &FsPath, quota: i64, body: Body) -> Response {
    let r = root.to_path_buf();
    let used = tokio::task::spawn_blocking(move || dir_size(&r)).await.unwrap_or(0);
    if let Some(parent) = file.parent() {
        let _ = tokio::fs::create_dir_all(parent).await;
    }
    let part = file.with_extension("part");
    let Ok(mut out) = tokio::fs::File::create(&part).await else { return StatusCode::INTERNAL_SERVER_ERROR.into_response() };
    let mut written: u64 = 0;
    let mut stream = body.into_data_stream();
    while let Some(chunk) = stream.next().await {
        let Ok(chunk) = chunk else {
            let _ = tokio::fs::remove_file(&part).await;
            return StatusCode::BAD_REQUEST.into_response();
        };
        written += chunk.len() as u64;
        if (used + written) as i64 > quota {
            drop(out);
            let _ = tokio::fs::remove_file(&part).await;
            return (StatusCode::INSUFFICIENT_STORAGE, "Your buddy's space limit is reached").into_response();
        }
        if out.write_all(&chunk).await.is_err() {
            let _ = tokio::fs::remove_file(&part).await;
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    }
    let _ = out.flush().await;
    drop(out);
    match tokio::fs::rename(&part, file).await {
        Ok(_) => StatusCode::OK.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn remove_file(file: &FsPath) -> Response {
    match tokio::fs::remove_file(file).await {
        Ok(_) => StatusCode::OK.into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::valid_name;

    #[test]
    fn names() {
        assert!(valid_name("a1b2c3"));
        assert!(!valid_name("../config"));
        assert!(!valid_name(""));
    }
}
