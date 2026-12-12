//! Files Advanced (M7):
//! - Recycle Bin (`<files_root>/.feather-trash/`) with move-to-trash, restore, and empty
//! - ZFS Snapshot Browser for any file/folder path
//! - Expiring & Argon2id-password-protected public share links (`/api/share/{token}`).

use std::{net::SocketAddr, path::PathBuf};

use argon2::{
    Argon2,
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
};
use axum::{
    Json,
    extract::{ConnectInfo, Path, Query, Request, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tower::ServiceExt;
use tower_http::services::ServeFile;

use super::files::Root;
use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    state::AppState,
    sys,
};

const TRASH_DIR_NAME: &str = ".feather-trash";

#[derive(Deserialize)]
pub struct BookmarkChange {
    path: String,
    saved: bool,
}

pub async fn bookmarks(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Vec<String>>> {
    user.require_scope("read")?;
    let paths = sqlx::query_scalar("SELECT path FROM file_bookmarks WHERE user_id = ? ORDER BY path")
        .bind(user.id)
        .fetch_all(&state.db)
        .await?;
    Ok(Json(paths))
}

pub async fn save_bookmark(
    user: AuthUser,
    State(state): State<AppState>,
    Json(change): Json<BookmarkChange>,
) -> ApiResult<StatusCode> {
    user.require_scope("read")?;
    if change.path.len() > 4096 {
        return Err(AppError::BadRequest("bookmark path is too long".into()));
    }
    if change.saved {
        let root = Root::open(&state)?;
        let folder = root.existing(&change.path)?;
        super::access::Access::for_user(&state, &user).await?.check(&folder)?;
        if !folder.is_dir() {
            return Err(AppError::BadRequest("bookmarks must point to a folder".into()));
        }
        let path = root.to_virtual(&folder);
        if path == "/" || path.split('/').any(|part| part.starts_with('.')) {
            return Err(AppError::BadRequest("choose a visible folder below All files".into()));
        }
        let result = sqlx::query(
            "INSERT INTO file_bookmarks (user_id, path)
             SELECT ?, ? WHERE (SELECT count(*) FROM file_bookmarks WHERE user_id = ?) < 250
              OR EXISTS (SELECT 1 FROM file_bookmarks WHERE user_id = ? AND path = ?)
             ON CONFLICT(user_id, path) DO UPDATE SET path = excluded.path",
        )
        .bind(user.id)
        .bind(&path)
        .bind(user.id)
        .bind(user.id)
        .bind(&path)
        .execute(&state.db)
        .await?;
        if result.rows_affected() == 0 {
            return Err(AppError::Conflict("bookmark limit reached".into()));
        }
    } else {
        // A disconnected drive or renamed folder must not prevent removal.
        sqlx::query("DELETE FROM file_bookmarks WHERE user_id = ? AND path = ?")
            .bind(user.id)
            .bind(change.path)
            .execute(&state.db)
            .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Recycle Bin
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct TrashItem {
    pub id: i64,
    pub trash_name: String,
    pub original_virtual_path: String,
    pub is_dir: bool,
    pub size_bytes: i64,
    pub deleted_by: Option<String>,
    pub deleted_at: i64,
}

fn trash_dir(state: &AppState) -> ApiResult<PathBuf> {
    let root = std::fs::canonicalize(&state.cfg.files_root)
        .map_err(|_| AppError::Unavailable(format!("{} does not exist", state.cfg.files_root.display())))?;
    let dir = root.join(TRASH_DIR_NAME);
    std::fs::create_dir_all(&dir).map_err(|e| AppError::Internal(e.into()))?;
    Ok(dir)
}

#[derive(Deserialize)]
pub struct TrashMoveBody {
    paths: Vec<String>,
}

pub async fn move_to_trash(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(body): Json<TrashMoveBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    if body.paths.is_empty() {
        return Err(AppError::BadRequest("no paths specified".into()));
    }
    let root = Root::open(&state)?;
    let mut moved = 0usize;
    let mut ids: Vec<i64> = Vec::new();

    for vpath in &body.paths {
        let real = root.existing(vpath)?;
        ids.push(trash_path(&state, &root, &real, &user.username).await?);
        moved += 1;
    }

    db::audit(&state.db, Some(&user.username), "files.trash", Some(&format!("{moved} item(s)")), Some(addr.ip())).await;
    Ok(Json(json!({ "trashed": moved, "ids": ids })))
}

/// Moves one file or folder into the recycle bin and records it. Returns the bin entry id.
pub(crate) async fn trash_path(state: &AppState, root: &Root, real: &std::path::Path, username: &str) -> ApiResult<i64> {
    let tdir = trash_dir(state)?;
    let normalized = root.to_virtual(real);
    if normalized == "/" || normalized.starts_with(&format!("/{TRASH_DIR_NAME}")) {
        return Err(AppError::BadRequest("cannot move root or trash directory into trash".into()));
    }
    let meta = std::fs::metadata(real).map_err(|e| AppError::Internal(e.into()))?;
    let is_dir = meta.is_dir();
    let size_bytes = if is_dir { 0 } else { meta.len() as i64 };
    let mut rnd = [0u8; 6];
    OsRng.fill_bytes(&mut rnd);
    let base = real.file_name().and_then(|n| n.to_str()).unwrap_or("item");
    let trash_name = format!("{}_{}_{}", db::now(), hex::encode(rnd), base);
    super::sync::remember_deletion(state, &normalized).await?;
    std::fs::rename(real, tdir.join(&trash_name)).map_err(|e| AppError::Internal(e.into()))?;
    let inserted = sqlx::query(
        "INSERT INTO file_trash_items (trash_name, original_virtual_path, is_dir, size_bytes, deleted_by, deleted_at)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&trash_name)
    .bind(&normalized)
    .bind(i64::from(is_dir))
    .bind(size_bytes)
    .bind(username)
    .bind(db::now())
    .execute(&state.db)
    .await?;
    Ok(inserted.last_insert_rowid())
}

/// Puts a bin entry back where it came from (or next to it if that name is taken).
/// Returns the restored virtual path.
pub(crate) async fn restore_entry(state: &AppState, id: i64) -> ApiResult<String> {
    let row: Option<(String, String)> = sqlx::query_as("SELECT trash_name, original_virtual_path FROM file_trash_items WHERE id = ?").bind(id).fetch_optional(&state.db).await?;
    let Some((trash_name, orig_virtual)) = row else {
        return Err(AppError::NotFound);
    };
    let src = trash_dir(state)?.join(&trash_name);
    if !src.exists() {
        let _ = sqlx::query("DELETE FROM file_trash_items WHERE id = ?").bind(id).execute(&state.db).await;
        return Err(AppError::NotFound);
    }
    let root = Root::open(state)?;
    let parent_v = std::path::Path::new(&orig_virtual).parent().map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_else(|| "/".into());
    let parent_v = if parent_v.is_empty() { "/".to_owned() } else { parent_v };
    let file_name = std::path::Path::new(&orig_virtual).file_name().and_then(|n| n.to_str()).unwrap_or("restored");
    // Recreate missing parent folders (an album folder may have been removed meanwhile).
    if root.existing(&parent_v).is_err() {
        let mut dir = root.existing("/")?;
        for part in parent_v.split('/').filter(|p| !p.is_empty()) {
            dir.push(part);
        }
        std::fs::create_dir_all(&dir).map_err(|e| AppError::Internal(e.into()))?;
    }
    let mut dest = root.child(&parent_v, file_name)?;
    if dest.exists() {
        dest = root.child(&parent_v, &format!("restored_{}_{}", db::now(), file_name))?;
    }
    std::fs::rename(&src, &dest).map_err(|e| AppError::Internal(e.into()))?;
    sqlx::query("DELETE FROM file_trash_items WHERE id = ?").bind(id).execute(&state.db).await?;
    Ok(root.to_virtual(&dest))
}

/// Deletes a bin entry for good.
pub(crate) async fn purge_entry(state: &AppState, id: i64) -> ApiResult<()> {
    let row: Option<(String,)> = sqlx::query_as("SELECT trash_name FROM file_trash_items WHERE id = ?").bind(id).fetch_optional(&state.db).await?;
    let Some((trash_name,)) = row else {
        return Err(AppError::NotFound);
    };
    let path = trash_dir(state)?.join(&trash_name);
    if path.is_dir() {
        let _ = std::fs::remove_dir_all(&path);
    } else if path.exists() {
        let _ = std::fs::remove_file(&path);
    }
    sqlx::query("DELETE FROM file_trash_items WHERE id = ?").bind(id).execute(&state.db).await?;
    Ok(())
}

pub async fn list_trash(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let items: Vec<TrashItem> = sqlx::query_as(
        "SELECT id, trash_name, original_virtual_path, is_dir != 0 AS is_dir, size_bytes, deleted_by, deleted_at
         FROM file_trash_items ORDER BY deleted_at DESC",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn restore_trash(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT trash_name, original_virtual_path FROM file_trash_items WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    let Some((trash_name, orig_virtual)) = row else {
        return Err(AppError::NotFound);
    };
    let tdir = trash_dir(&state)?;
    let src = tdir.join(&trash_name);
    if !src.exists() {
        let _ = sqlx::query("DELETE FROM file_trash_items WHERE id = ?").bind(id).execute(&state.db).await;
        return Err(AppError::NotFound);
    }
    let root = Root::open(&state)?;
    let parent_v = std::path::Path::new(&orig_virtual)
        .parent()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|| "/".into());
    let file_name = std::path::Path::new(&orig_virtual)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("restored");
    let mut dest = root.child(if parent_v.is_empty() { "/" } else { &parent_v }, file_name)?;
    if dest.exists() {
        let alt = format!("restored_{}_{}", db::now(), file_name);
        dest = root.child(if parent_v.is_empty() { "/" } else { &parent_v }, &alt)?;
    }
    std::fs::rename(&src, &dest).map_err(|e| AppError::Internal(e.into()))?;
    sqlx::query("DELETE FROM file_trash_items WHERE id = ?").bind(id).execute(&state.db).await?;
    let restored_virtual = root.to_virtual(&dest);
    db::audit(&state.db, Some(&user.username), "files.trash_restore", Some(&restored_virtual), Some(addr.ip())).await;
    Ok(Json(json!({ "restoredPath": restored_virtual })))
}

pub async fn purge_trash_item(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let row: Option<(String,)> = sqlx::query_as("SELECT trash_name FROM file_trash_items WHERE id = ?")
        .bind(id)
        .fetch_optional(&state.db)
        .await?;
    let Some((trash_name,)) = row else {
        return Err(AppError::NotFound);
    };
    let path = trash_dir(&state)?.join(&trash_name);
    if path.is_dir() {
        let _ = std::fs::remove_dir_all(&path);
    } else if path.exists() {
        let _ = std::fs::remove_file(&path);
    }
    sqlx::query("DELETE FROM file_trash_items WHERE id = ?").bind(id).execute(&state.db).await?;
    Ok(Json(json!({ "purged": true })))
}

pub async fn empty_trash(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let tdir = trash_dir(&state)?;
    if let Ok(entries) = std::fs::read_dir(&tdir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                let _ = std::fs::remove_dir_all(&p);
            } else {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
    sqlx::query("DELETE FROM file_trash_items").execute(&state.db).await?;
    db::audit(&state.db, Some(&user.username), "files.trash_emptied", None, Some(addr.ip())).await;
    Ok(Json(json!({ "emptied": true })))
}

// ---------------------------------------------------------------------------
// Snapshot Browser (ZFS `.zfs/snapshot` + zfs list -t snapshot)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct SnapshotPathQuery {
    path: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSnapshotVersion {
    pub snapshot: String,
    pub created: String,
    pub relative_path: String,
    pub browse_path: Option<String>,
}

pub async fn list_path_snapshots(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<SnapshotPathQuery>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let root = Root::open(&state)?;
    let real = root.existing(&q.path)?;
    let vpath = root.to_virtual(&real);

    let mut versions = Vec::new();
    // Walk ancestors looking for a live ZFS `.zfs/snapshot` directory on Linux.
    let mut cur = real.as_path();
    loop {
        let snap_dir = cur.join(".zfs").join("snapshot");
        if snap_dir.is_dir()
            && let Ok(entries) = std::fs::read_dir(&snap_dir)
        {
            let rel = real.strip_prefix(cur).unwrap_or(std::path::Path::new(""));
            for entry in entries.flatten() {
                let sname = entry.file_name().to_string_lossy().into_owned();
                let candidate = entry.path().join(rel);
                if candidate.exists() {
                    let created = entry
                        .metadata()
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs().to_string())
                        .unwrap_or_default();
                    versions.push(FileSnapshotVersion {
                        snapshot: sname,
                        created,
                        relative_path: rel.to_string_lossy().replace('\\', "/"),
                        browse_path: Some(root.to_virtual(&candidate)),
                    });
                }
            }
            break;
        }
        let Some(parent) = cur.parent() else { break };
        cur = parent;
    }

    // Also include ZFS CLI snapshot names if `zfs` is installed and no `.zfs` mount was walked.
    if versions.is_empty()
        && let Ok(out) = sys::run("zfs", ["list", "-Hp", "-t", "snapshot", "-o", "name,creation"], None, sys::SHORT).await
        && out.success()
    {
        for line in out.stdout.lines() {
            let mut cols = line.split('\t');
            if let (Some(name), Some(created)) = (cols.next(), cols.next()) {
                versions.push(FileSnapshotVersion {
                    snapshot: name.to_owned(),
                    created: created.to_owned(),
                    relative_path: vpath.clone(),
                    browse_path: None,
                });
            }
        }
    }

    Ok(Json(json!({
        "path": vpath,
        "versions": versions,
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressBody {
    folder: String,
    archive_name: String,
    paths: Vec<String>,
}

/// `POST /api/files/compress` — bundle selected files/folders inside `files_root` into a `.zip` archive (Wave 2).
pub async fn compress_files(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(body): Json<CompressBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    if body.paths.is_empty() {
        return Err(AppError::BadRequest("select at least one file or folder".into()));
    }
    let mut name = body.archive_name.trim().to_owned();
    if !name.to_ascii_lowercase().ends_with(".zip") {
        name.push_str(".zip");
    }
    let root = Root::open(&state)?;
    let dest = root.child(&body.folder, &name)?;
    if dest.exists() {
        return Err(AppError::Conflict(format!("`{name}` already exists")));
    }

    let mut sources = Vec::new();
    for vp in &body.paths {
        sources.push(root.existing(vp)?);
    }
    let dest_clone = dest.clone();
    let count = tokio::task::spawn_blocking(move || -> Result<usize, String> {
        use std::io::Write;
        let file = std::fs::File::create(&dest_clone).map_err(|e| e.to_string())?;
        let mut zw = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let mut written = 0usize;

        fn add_entry<W: Write + std::io::Seek>(
            zw: &mut zip::ZipWriter<W>,
            opts: zip::write::SimpleFileOptions,
            path: &std::path::Path,
            prefix: &str,
            written: &mut usize,
        ) -> Result<(), String> {
            if path.is_file() {
                let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
                zw.start_file(prefix, opts).map_err(|e| e.to_string())?;
                zw.write_all(&bytes).map_err(|e| e.to_string())?;
                *written += 1;
            } else if path.is_dir() {
                for entry in std::fs::read_dir(path).map_err(|e| e.to_string())?.flatten() {
                    let child = entry.path();
                    let cname = entry.file_name().to_string_lossy().into_owned();
                    if cname.starts_with(".feather-trash") {
                        continue;
                    }
                    let next = format!("{prefix}/{cname}");
                    add_entry(zw, opts, &child, &next, written)?;
                }
            }
            Ok(())
        }

        for src in sources {
            let base = src.file_name().and_then(|n| n.to_str()).unwrap_or("item").to_owned();
            add_entry(&mut zw, opts, &src, &base, &mut written)?;
        }
        zw.finish().map_err(|e| e.to_string())?;
        Ok(written)
    })
    .await
    .map_err(|e| AppError::Internal(e.into()))?
    .map_err(AppError::BadRequest)?;

    let vpath = root.to_virtual(&dest);
    db::audit(&state.db, Some(&user.username), "files.compress", Some(&vpath), Some(addr.ip())).await;
    Ok(Json(json!({ "archive": vpath, "files": count })))
}

// ---------------------------------------------------------------------------
// Expiring & Password-Protected Share Links
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ShareLinkPublic {
    pub id: i64,
    pub token: String,
    pub virtual_path: String,
    pub created_by: Option<String>,
    pub has_password: bool,
    pub expires_at: Option<i64>,
    pub max_downloads: Option<i64>,
    pub download_count: i64,
    pub created_at: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateShareLinkBody {
    path: String,
    password: Option<String>,
    expires_in_hours: Option<i64>,
    max_downloads: Option<i64>,
}

pub async fn list_links(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let links: Vec<ShareLinkPublic> = sqlx::query_as(
        "SELECT id, token, virtual_path, created_by,
                (password_hash IS NOT NULL AND password_hash != '') AS has_password,
                expires_at, max_downloads, download_count, created_at
         FROM file_share_links ORDER BY created_at DESC",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!({ "links": links })))
}

pub async fn create_link(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(body): Json<CreateShareLinkBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let root = Root::open(&state)?;
    let real = root.existing(&body.path)?;
    if real.is_dir() {
        return Err(AppError::BadRequest("share links currently support files (zip a folder to share it)".into()));
    }
    let vpath = root.to_virtual(&real);

    let mut raw = [0u8; 18];
    OsRng.fill_bytes(&mut raw);
    let token = hex::encode(raw);

    let password_hash = if let Some(pw) = body.password.as_deref().filter(|s| !s.is_empty()) {
        let salt = SaltString::generate(&mut OsRng);
        let hash = Argon2::default()
            .hash_password(pw.as_bytes(), &salt)
            .map_err(|e| AppError::Internal(anyhow::anyhow!("hash share password: {e}")))?
            .to_string();
        Some(hash)
    } else {
        None
    };

    let now = db::now();
    let expires_at = body
        .expires_in_hours
        .filter(|&h| h > 0)
        .map(|h| now + h.min(24 * 365) * 3600);
    let max_downloads = body.max_downloads.filter(|&n| n > 0);

    let res = sqlx::query(
        "INSERT INTO file_share_links (token, virtual_path, created_by, password_hash, expires_at, max_downloads, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&token)
    .bind(&vpath)
    .bind(&user.username)
    .bind(&password_hash)
    .bind(expires_at)
    .bind(max_downloads)
    .bind(now)
    .execute(&state.db)
    .await?;

    db::audit(&state.db, Some(&user.username), "files.share_link_created", Some(&vpath), Some(addr.ip())).await;
    Ok(Json(json!({
        "id": res.last_insert_rowid(),
        "token": token,
        "url": format!("/api/share/{token}"),
        "expiresAt": expires_at,
        "hasPassword": password_hash.is_some(),
    })))
}

pub async fn delete_link(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let res = sqlx::query("DELETE FROM file_share_links WHERE id = ?")
        .bind(id)
        .execute(&state.db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(Json(json!({ "deleted": true })))
}

#[derive(Deserialize)]
pub struct ShareDownloadQuery {
    password: Option<String>,
}

fn share_password_html(token: &str, filename: &str, err: Option<&str>) -> String {
    let safe_file = filename.replace('<', "&lt;").replace('>', "&gt;");
    let err_html = err
        .map(|e| format!("<div style=\"margin-top:12px;padding:10px 12px;border-radius:12px;background:#FBE7EC;color:#B23A55;font-size:13px\">{e}</div>"))
        .unwrap_or_default();
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>Shared File · Feather OS</title></head>\
         <body style=\"margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;background:#F1F2EE;font-family:Inter,system-ui,sans-serif;color:#16181D;padding:20px\">\
         <form method=\"POST\" action=\"/api/share/{token}\" style=\"width:100%;max-width:400px;background:#FFFFFF;border:1px solid #E5E6E1;border-radius:24px;padding:28px;box-shadow:0 10px 28px -14px rgba(22,24,29,0.16)\">\
         <div style=\"font-weight:800;font-size:20px;letter-spacing:-0.02em\">Feather OS Share</div>\
         <p style=\"margin:8px 0 18px;font-size:14px;color:#646973\">Enter the password to download <strong style=\"color:#16181D\">{safe_file}</strong>.</p>\
         <input type=\"password\" name=\"password\" required autofocus placeholder=\"Share password\" style=\"width:100%;box-sizing:border-box;height:44px;padding:0 14px;border-radius:14px;border:1px solid #E5E6E1;font-size:14px;outline:none\">\
         {err_html}\
         <button type=\"submit\" style=\"margin-top:16px;width:100%;height:44px;border:0;border-radius:999px;background:#0F766E;color:#FFFFFF;font-weight:600;font-size:14px;cursor:pointer\">Download file</button>\
         </form></body></html>"
    )
}

/// Public unauthenticated share-link download endpoint (`GET` or `POST /api/share/{token}`).
/// Accepts password via `POST` body (`password=...` or JSON `{"password":"..."}`),
/// `X-Share-Password` header, or legacy `?password=` query parameter.
pub async fn download_shared(
    State(state): State<AppState>,
    Path(token): Path<String>,
    Query(q): Query<ShareDownloadQuery>,
    req: Request,
) -> ApiResult<Response> {
    let accept_html = req
        .headers()
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|a| a.contains("text/html"));
    let header_pw = req
        .headers()
        .get("x-share-password")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let is_post = req.method() == axum::http::Method::POST;

    // Extract optional POST body password before handing a clean GET request to ServeFile.
    let (parts, body) = req.into_parts();
    let mut body_pw: Option<String> = None;
    if is_post
        && let Ok(bytes) = axum::body::to_bytes(body, 16 * 1024).await
    {
        if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
            body_pw = v.get("password").and_then(Value::as_str).map(str::to_owned);
        } else if let Ok(s) = std::str::from_utf8(&bytes) {
            for pair in s.split('&') {
                if let Some((k, v)) = pair.split_once('=')
                    && k == "password"
                {
                    body_pw = Some(v.replace('+', " "));
                }
            }
        }
    }

    type LinkRow = (i64, String, Option<String>, Option<i64>, Option<i64>, i64);
    let row: Option<LinkRow> = sqlx::query_as(
        "SELECT id, virtual_path, password_hash, expires_at, max_downloads, download_count
         FROM file_share_links WHERE token = ?",
    )
    .bind(&token)
    .fetch_optional(&state.db)
    .await?;
    let Some((id, vpath, password_hash, expires_at, max_downloads, download_count)) = row else {
        return Err(AppError::NotFound);
    };

    if let Some(exp) = expires_at
        && db::now() >= exp
    {
        return Err(AppError::BadRequest("this share link has expired".into()));
    }
    if let Some(max) = max_downloads
        && download_count >= max
    {
        return Err(AppError::BadRequest("this share link has reached its download limit".into()));
    }

    let root = Root::open(&state)?;
    let real = root.existing(&vpath)?;
    let name = real.file_name().and_then(|n| n.to_str()).unwrap_or("download").to_owned();

    if let Some(hash_str) = password_hash.as_deref() {
        let supplied = body_pw.or(header_pw).or(q.password);
        let Some(supplied) = supplied.as_deref().filter(|s| !s.is_empty()) else {
            if accept_html {
                return Ok((
                    StatusCode::UNAUTHORIZED,
                    [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                    share_password_html(&token, &name, None),
                )
                    .into_response());
            }
            return Ok((
                StatusCode::UNAUTHORIZED,
                Json(json!({
                    "passwordRequired": true,
                    "error": "a password is required to access this shared file",
                })),
            )
                .into_response());
        };
        let parsed = PasswordHash::new(hash_str)
            .map_err(|_| AppError::Internal(anyhow::anyhow!("corrupt share password hash")))?;
        if Argon2::default().verify_password(supplied.as_bytes(), &parsed).is_err() {
            if accept_html {
                return Ok((
                    StatusCode::UNAUTHORIZED,
                    [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                    share_password_html(&token, &name, Some("Incorrect password. Please try again.")),
                )
                    .into_response());
            }
            return Err(AppError::Unauthorized);
        }
    }

    let claimed = sqlx::query("UPDATE file_share_links SET download_count = download_count + 1
        WHERE id=? AND (expires_at IS NULL OR expires_at>?) AND (max_downloads IS NULL OR download_count<max_downloads)")
        .bind(id).bind(db::now()).execute(&state.db).await?;
    if claimed.rows_affected() != 1 { return Err(AppError::NotFound); }
    super::insights::record_receipt(&state, "files", id, &parts.headers, "download").await;

    let mut serve_parts = parts;
    serve_parts.method = axum::http::Method::GET;
    let serve_req = Request::from_parts(serve_parts, axum::body::Body::empty());
    let mut resp = match ServeFile::new(&real).oneshot(serve_req).await {
        Ok(r) => r.into_response(),
        Err(never) => match never {},
    };
    let safe_name = name.replace(['"', '\\', '\r', '\n'], "_");
    if let Ok(val) = HeaderValue::from_str(&format!("attachment; filename=\"{safe_name}\"")) {
        resp.headers_mut().insert(header::CONTENT_DISPOSITION, val);
    }
    Ok(resp)
}
