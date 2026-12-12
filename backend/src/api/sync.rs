//! Deduplicated SHA-256 Delta Sync & Inbox Upload API for Feather Companion Clients (Wave 4).
//!
//! Writes strictly inside `<files_root>/Backups/<device>/<folder>/` (and `<files_root>/Inbox/`
//! for Android Share Sheet pushes), validates every path component, and verifies SHA-256
//! checksums before atomically committing each uploaded file.

use std::path::{Component, Path, PathBuf};

use std::time::{Duration, UNIX_EPOCH};

use axum::{
    Json,
    body::Bytes,
    extract::{Query, State},
    http::HeaderMap,
};
use tokio::io::AsyncWriteExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    state::AppState,
};

/// Maximum single sync file payload accepted per request (128 MiB).
pub const MAX_SYNC_UPLOAD: usize = 128 * 1024 * 1024;
/// Largest piece of a chunked backup upload (files of any size go in pieces).
pub const MAX_SYNC_CHUNK: usize = 32 * 1024 * 1024;

#[derive(Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SyncFileManifest {
    pub rel_path: String,
    pub size: u64,
    pub mtime: Option<i64>,
    /// May be left empty: the server then decides from size + modified time
    /// and lists files it can't decide on under `needHash`.
    #[serde(default)]
    pub sha256: String,
}

#[derive(Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SyncCheckBody {
    pub device_id: String,
    pub target_folder: String,
    pub files: Vec<SyncFileManifest>,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SyncCheckResponse {
    pub target_root: String,
    pub checked_count: usize,
    pub up_to_date_count: usize,
    pub missing_or_modified: Vec<String>,
    /// Only absent files with no recorded user deletion are safe to repair.
    pub repairable: Vec<String>,
    /// Same size as the server's copy but a different time: send the SHA-256
    /// so the server can tell (only when the request left it out).
    pub need_hash: Vec<String>,
    /// Bytes already received for files that were partly uploaded before.
    pub partial: std::collections::HashMap<String, u64>,
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Same,
    Missing,
    NeedHash,
}

fn valid_segment(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s != "."
        && s != ".."
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn check_destination(root: &Path, path: &Path) -> ApiResult<()> {
    for part in path.ancestors().take_while(|p| *p != root) {
        match std::fs::symlink_metadata(part) {
            Ok(meta) if meta.is_symlink() => return Err(AppError::Forbidden("Invalid backup path".into())),
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    Ok(())
}

fn sanitize_rel_path(rel: &str) -> Result<PathBuf, AppError> {
    let clean = rel.replace('\\', "/");
    let mut out = PathBuf::new();
    for comp in Path::new(clean.trim_start_matches('/')).components() {
        match comp {
            Component::Normal(p) => {
                let s = p.to_string_lossy();
                if s.is_empty() || s.contains('\0') {
                    return Err(AppError::BadRequest("invalid relPath".into()));
                }
                out.push(p);
            }
            Component::CurDir => {}
            _ => return Err(AppError::BadRequest("path traversal is not allowed".into())),
        }
    }
    if out.as_os_str().is_empty() {
        return Err(AppError::BadRequest("relPath cannot be empty".into()));
    }
    Ok(out)
}

/// SHA-256 of a file, read in pieces so large videos never sit in memory.
fn sha256_path(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn file_mtime(meta: &std::fs::Metadata) -> Option<i64> {
    meta.modified().ok()?.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs() as i64)
}

/// Stamps a backed-up file with the phone's modified time, so later checks can
/// trust size + time instead of reading the whole file again.
fn set_mtime(path: &Path, secs: i64) {
    if secs <= 0 {
        return;
    }
    if let Ok(f) = std::fs::File::options().write(true).open(path) {
        let _ = f.set_modified(UNIX_EPOCH + Duration::from_secs(secs as u64));
    }
}

/// Decides whether the copy on the server already matches the phone's file.
fn verdict(full: &Path, size: u64, mtime: Option<i64>, sha: &str) -> Verdict {
    let Ok(meta) = std::fs::metadata(full) else { return Verdict::Missing };
    if !meta.is_file() || meta.len() != size {
        return Verdict::Missing;
    }
    if let (Some(want), Some(have)) = (mtime, file_mtime(&meta))
        && want > 0
        && want == have
    {
        return Verdict::Same;
    }
    if sha.trim().is_empty() {
        return Verdict::NeedHash;
    }
    let same = sha256_path(full).map(|actual| actual.eq_ignore_ascii_case(sha.trim())).unwrap_or(false);
    if same && let Some(t) = mtime {
        set_mtime(full, t);
    }
    if same { Verdict::Same } else { Verdict::Missing }
}

#[cfg(test)]
fn is_unchanged(full: &Path, size: u64, mtime: Option<i64>, sha: &str) -> bool {
    verdict(full, size, mtime, sha) == Verdict::Same
}

/// Compare client file hashes against `/DATA/Backups/<device>/<folder>/` and return only missing or modified paths.
#[utoipa::path(
    post,
    path = "/api/v1/sync/check",
    tag = "companion",
    request_body = SyncCheckBody,
    responses((status = 200, body = SyncCheckResponse))
)]
pub async fn check_delta(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<SyncCheckBody>,
) -> ApiResult<Json<SyncCheckResponse>> {
    user.require_scope("files")?;
    if !valid_segment(&body.device_id) || !valid_segment(&body.target_folder) {
        return Err(AppError::BadRequest("invalid deviceId or targetFolder".into()));
    }

    let root = std::fs::canonicalize(&state.cfg.files_root)
        .map_err(|_| AppError::Unavailable(format!("{} does not exist", state.cfg.files_root.display())))?;
    let base = root.join("Backups").join(&body.device_id).join(&body.target_folder);
    check_destination(&root, &base)?;
    super::access::sync_owner(&state,&user,&body.device_id).await?;
    let checked_count = body.files.len();
    let mut checks = Vec::with_capacity(body.files.len());
    for f in body.files {
        let rel = sanitize_rel_path(&f.rel_path)?;
        let path = base.join(rel);
        check_destination(&root,&path)?;
        checks.push((path, f));
    }
    let (up_to_date_count, missing_or_modified, need_hash, partial) = tokio::task::spawn_blocking(move || {
        let mut up = 0usize;
        let mut missing = Vec::new();
        let mut need_hash = Vec::new();
        let mut partial = std::collections::HashMap::new();
        for (full, f) in checks {
            match verdict(&full, f.size, f.mtime, &f.sha256) {
                Verdict::Same => up += 1,
                Verdict::NeedHash => need_hash.push(f.rel_path),
                Verdict::Missing => {
                    if let Ok(m) = std::fs::metadata(super::files::partial_path(&full))
                        && m.len() > 0
                        && m.len() < f.size
                    {
                        partial.insert(f.rel_path.clone(), m.len());
                    }
                    missing.push(f.rel_path);
                }
            }
        }
        (up, missing, need_hash, partial)
    })
    .await
    .map_err(|e| AppError::Internal(e.into()))?;

    let prefix = format!("/Backups/{}/{}", body.device_id, body.target_folder);
    let deleted: std::collections::HashSet<String> = sqlx::query_scalar::<_,String>(
        "SELECT path FROM sync_deletions WHERE path=? OR path=? OR substr(path,1,length(?)+1)=? || '/'")
        .bind(format!("/Backups/{}", body.device_id)).bind(&prefix).bind(&prefix).bind(&prefix)
        .fetch_all(&state.db).await?.into_iter().collect();
    let mut repairable = Vec::new();
    for rel in &missing_or_modified {
        let clean = sanitize_rel_path(rel)?.to_string_lossy().replace('\\', "/");
        let path = format!("{prefix}/{clean}");
        if !Path::new(&path).ancestors().any(|p| deleted.contains(p.to_string_lossy().as_ref()))
            && !tokio::fs::try_exists(root.join(path.trim_start_matches('/'))).await? {
            repairable.push(rel.clone());
        }
    }
    Ok(Json(SyncCheckResponse {
        target_root: format!("/Backups/{}/{}", body.device_id, body.target_folder),
        checked_count,
        up_to_date_count,
        missing_or_modified,
        repairable,
        need_hash,
        partial,
    }))
}

/// Upload a synced file with SHA-256 verification (`X-Device-Id`, `X-Target-Folder`, `X-Rel-Path`, `X-Sha256`).
#[utoipa::path(
    post,
    path = "/api/v1/sync/upload",
    tag = "companion",
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses((status = 200, description = "file verified and stored"), (status = 400, description = "checksum mismatch"))
)]
pub async fn upload_file(
    State(state): State<AppState>,
    user: AuthUser,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    user.require_scope("files")?;
    let device_id = headers
        .get("x-device-id")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .trim();
    let target_folder = headers
        .get("x-target-folder")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .trim();
    let rel_raw = headers
        .get("x-rel-path")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .trim();
    let expected_sha = headers
        .get("x-sha256")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .trim();

    if !valid_segment(device_id) || !valid_segment(target_folder) {
        return Err(AppError::BadRequest("missing or invalid X-Device-Id / X-Target-Folder headers".into()));
    }
    let rel = sanitize_rel_path(rel_raw)?;
    let actual_sha = hex::encode(Sha256::digest(&body));
    if !expected_sha.is_empty() && !actual_sha.eq_ignore_ascii_case(expected_sha) {
        return Err(AppError::BadRequest(format!(
            "SHA-256 mismatch: expected {expected_sha}, got {actual_sha}"
        )));
    }

    let root = std::fs::canonicalize(&state.cfg.files_root)
        .map_err(|_| AppError::Unavailable(format!("{} does not exist", state.cfg.files_root.display())))?;
    let dest = root.join("Backups").join(device_id).join(target_folder).join(&rel);
    check_destination(&root,&dest)?;
    super::access::sync_owner(&state,&user,device_id).await?;
    feather_core::volumes::require(&dest,false)?;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| AppError::Internal(e.into()))?;
    }
    feather_core::durable::reserve(&dest, body.len() as u64)?;
    feather_core::durable::replace(&dest, &body).await?;
    if let Some(t) = headers.get("x-mtime").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<i64>().ok()) {
        set_mtime(&dest, t);
    }

    let _ = sqlx::query(
        "INSERT INTO device_sync_runs (device_id, target_folder, files_checked, files_uploaded, bytes_uploaded, synced_at)
         VALUES (?, ?, 1, 1, ?, ?)",
    )
    .bind(device_id)
    .bind(target_folder)
    .bind(body.len() as i64)
    .bind(db::now())
    .execute(&state.db)
    .await;

    Ok(Json(json!({
        "stored": true,
        "path": format!("/Backups/{device_id}/{target_folder}/{}", rel.to_string_lossy().replace('\\', "/")),
        "bytes": body.len(),
        "sha256": actual_sha,
    })))
}

#[derive(Deserialize, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct ChunkQuery {
    device_id: String,
    target_folder: String,
    rel_path: String,
    #[serde(default)]
    offset: u64,
    total: Option<u64>,
    sha256: Option<String>,
    mtime: Option<i64>,
    transfer_id: Option<String>,
    #[serde(default)]
    repair_only: bool,
}

pub(crate) async fn remember_deletion(state: &AppState, path: &str) -> ApiResult<()> {
    if path.starts_with("/Backups/") {
        sqlx::query("INSERT OR IGNORE INTO sync_deletions(path) VALUES (?)")
            .bind(path).execute(&state.db).await?;
    }
    Ok(())
}

fn chunk_partial(dest: &Path, q: &ChunkQuery) -> ApiResult<PathBuf> {
    let Some(id) = q.transfer_id.as_deref() else { return Ok(super::files::partial_path(dest)); };
    if id.len() != 64 || !id.bytes().all(|c| c.is_ascii_hexdigit()) ||
        q.sha256.as_deref().is_some_and(|sha| sha != id) {
        return Err(AppError::BadRequest("invalid transfer identity".into()));
    }
    let key = Sha256::digest(format!("{}:{id}", dest.display()).as_bytes());
    Ok(super::files::partial_path(&dest.with_file_name(hex::encode(key))))
}

fn chunk_target(state: &AppState, q: &ChunkQuery) -> ApiResult<PathBuf> {
    if !valid_segment(&q.device_id) || !valid_segment(&q.target_folder) {
        return Err(AppError::BadRequest("invalid deviceId or targetFolder".into()));
    }
    let rel = sanitize_rel_path(&q.rel_path)?;
    let root = std::fs::canonicalize(&state.cfg.files_root)
        .map_err(|_| AppError::Unavailable(format!("{} does not exist", state.cfg.files_root.display())))?;
    let dest = root.join("Backups").join(&q.device_id).join(&q.target_folder).join(rel);
    check_destination(&root,&dest)?;
    check_destination(&root,&chunk_partial(&dest,q)?)?;
    feather_core::volumes::require(&dest,false)?;
    Ok(dest)
}

/// `GET /api/v1/sync/chunk?deviceId=&targetFolder=&relPath=` — bytes already
/// received for a chunked backup upload, so a stopped upload can resume.
#[utoipa::path(get, path = "/api/v1/sync/chunk", tag = "sync", params(ChunkQuery),
    responses((status = 200, body = Object), (status = 401, description = "Unauthenticated"), (status = 403, description = "Insufficient permission")))]
pub async fn chunk_status(State(state): State<AppState>, user: AuthUser, Query(q): Query<ChunkQuery>) -> ApiResult<Json<Value>> {
    user.require_scope("files")?;
    let dest = chunk_target(&state, &q)?;
    super::access::sync_owner(&state,&user,&q.device_id).await?;
    let received = tokio::fs::metadata(chunk_partial(&dest, &q)?).await.map(|m| m.len()).unwrap_or(0);
    Ok(Json(json!({ "received": received })))
}

/// `PUT /api/v1/sync/chunk?deviceId=&targetFolder=&relPath=&offset=&total=&sha256=&mtime=`
/// — one piece of a backup file. Files of any size arrive this way; when the
/// last piece is in, the whole file is checked against `sha256` before it
/// replaces the old copy.
#[utoipa::path(put, path = "/api/v1/sync/chunk", tag = "sync", params(ChunkQuery), request_body(content = Vec<u8>, content_type="application/octet-stream"),
    responses((status = 200, body = Object), (status = 401, description = "Unauthenticated"), (status = 403, description = "Insufficient permission")))]
pub async fn upload_chunk(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<ChunkQuery>,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    user.require_scope("files")?;
    let total = q.total.ok_or_else(|| AppError::BadRequest("total size is required".into()))?;
    let dest = chunk_target(&state, &q)?;
    super::access::sync_owner(&state,&user,&q.device_id).await?;
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let guard = state.lock_stack(&format!("__sync_{}", dest.display()))?;
    let partial = chunk_partial(&dest, &q)?;
    if q.repair_only {
        let rel = sanitize_rel_path(&q.rel_path)?.to_string_lossy().replace('\\', "/");
        let path = format!("/Backups/{}/{}/{rel}",q.device_id,q.target_folder);
        let deleted: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sync_deletions
            WHERE path=? OR substr(?,1,length(path)+1)=path || '/')")
            .bind(&path).bind(&path).fetch_one(&state.db).await?;
        if deleted || tokio::fs::try_exists(&dest).await? {
            return Err(AppError::Conflict("Server copy changed during reconciliation".into()));
        }
    }
    if total > i64::MAX as u64 || q.offset > total || body.len() as u64 > total - q.offset
        || (total != 0 && body.is_empty()) {
        return Err(AppError::BadRequest("invalid chunk range".into()));
    }
    let mut current = tokio::fs::metadata(&partial).await.map(|m| m.len()).unwrap_or(0);
    // Offset 0 always starts over (the phone's file may have changed).
    if q.offset == 0 && current > 0 {
        tokio::fs::remove_file(&partial).await?;
        current = 0;
    }
    if q.offset != current {
        return Err(AppError::Conflict(format!("expected offset {current}")));
    }
    feather_core::durable::reserve(&partial, body.len() as u64)?;
    let mut file = tokio::fs::OpenOptions::new().create(true).append(true).open(&partial).await?;
    file.write_all(&body).await?;
    file.flush().await?;
    file.sync_all().await?;
    drop(file);
    if current == 0 { feather_core::durable::sync_dir(partial.parent().unwrap()).await?; }
    let received = q.offset + body.len() as u64;
    if received < total {
        return Ok(Json(json!({ "received": received, "done": false })));
    }

    let expected = q.transfer_id.clone().or_else(|| q.sha256.clone()).unwrap_or_default();
    let (p, d, mtime) = (partial.clone(), dest.clone(), q.mtime);
    let actual = tokio::task::spawn_blocking(move || -> std::io::Result<String> {
        let _guard = guard;
        let actual = sha256_path(&p)?;
        if expected.trim().is_empty() || actual.eq_ignore_ascii_case(expected.trim()) {
            if q.repair_only {
                // Publish only if the target is still absent.
                std::fs::hard_link(&p, &d)?;
                std::fs::remove_file(&p)?;
            } else {
                std::fs::rename(&p, &d)?;
            }
            if let Some(t) = mtime {
                set_mtime(&d, t);
            }
            #[cfg(unix)]
            if let Some(dir) = d.parent() {
                std::fs::File::open(dir)?.sync_all()?;
            }
        } else {
            let _ = std::fs::remove_file(&p);
        }
        Ok(actual)
    })
    .await
    .map_err(|e| AppError::Internal(e.into()))??;
    if let Some(expected) = q.transfer_id.as_deref().or(q.sha256.as_deref()).filter(|s| !s.trim().is_empty())
        && !actual.eq_ignore_ascii_case(expected.trim())
    {
        return Err(AppError::BadRequest(format!("SHA-256 mismatch: expected {expected}, got {actual}")));
    }

    let _ = sqlx::query(
        "INSERT INTO device_sync_runs (device_id, target_folder, files_checked, files_uploaded, bytes_uploaded, synced_at)
         VALUES (?, ?, 1, 1, ?, ?)",
    )
    .bind(&q.device_id)
    .bind(&q.target_folder)
    .bind(total as i64)
    .bind(db::now())
    .execute(&state.db)
    .await;

    Ok(Json(json!({ "received": received, "done": true, "sha256": actual })))
}

/// Android Share Sheet target (`POST /api/v1/sync/inbox` with `X-Filename` header -> `/DATA/Inbox/`).
pub async fn upload_inbox(
    State(state): State<AppState>,
    user: AuthUser,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    user.require_scope("files")?;
    let raw_name = headers
        .get("x-filename")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("shared-file.bin")
        .trim();
    let safe_name: String = raw_name
        .chars()
        .filter(|c| !matches!(c, '/' | '\\' | '\0') && !c.is_control())
        .take(180)
        .collect();
    if safe_name.is_empty() || safe_name == "." || safe_name == ".." {
        return Err(AppError::BadRequest("invalid X-Filename".into()));
    }
    let root = std::fs::canonicalize(&state.cfg.files_root)
        .map_err(|_| AppError::Unavailable(format!("{} does not exist", state.cfg.files_root.display())))?;
    let inbox = root.join("Inbox");
    feather_core::volumes::require(&inbox,false)?;
    std::fs::create_dir_all(&inbox).map_err(|e| AppError::Internal(e.into()))?;
    let mut dest = inbox.join(&safe_name);
    if dest.exists() {
        dest = inbox.join(format!("{}_{}", db::now(), safe_name));
    }
    feather_core::durable::reserve(&dest, body.len() as u64)?;
    feather_core::durable::replace(&dest, &body).await?;
    let final_name = dest.file_name().and_then(|n| n.to_str()).unwrap_or(&safe_name);
    Ok(Json(json!({
        "stored": true,
        "path": format!("/Inbox/{final_name}"),
        "bytes": body.len(),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_path_traversal_and_bad_segments() {
        assert!(sanitize_rel_path("Camera/IMG_001.jpg").is_ok());
        assert!(sanitize_rel_path("../etc/passwd").is_err());
        assert!(sanitize_rel_path("a/../../b").is_err());
        assert!(!valid_segment("../evil"));
        assert!(valid_segment("pixel-9-pro"));
    }

    #[test]
    fn unchanged_trusts_matching_mtime_then_hash() {
        let dir = std::env::temp_dir().join(format!("feather-sync-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.jpg");
        std::fs::write(&f, b"hello").unwrap();
        let sha = hex::encode(Sha256::digest(b"hello"));
        // Right hash, new time: matches and takes the phone's time.
        assert!(is_unchanged(&f, 5, Some(1_700_000_000), &sha));
        assert_eq!(file_mtime(&std::fs::metadata(&f).unwrap()), Some(1_700_000_000));
        // Same size and time: trusted without hashing.
        assert!(is_unchanged(&f, 5, Some(1_700_000_000), "not-a-hash"));
        // Different time and wrong hash: needs uploading.
        assert!(!is_unchanged(&f, 5, Some(1_700_000_001), "not-a-hash"));
        assert!(!is_unchanged(&f, 6, Some(1_700_000_000), &sha));
        // No hash sent: decided from size + time, or asked for.
        assert_eq!(verdict(&f, 5, Some(1_700_000_000), ""), Verdict::Same);
        assert_eq!(verdict(&f, 5, Some(1_600_000_000), ""), Verdict::NeedHash);
        assert_eq!(verdict(&f, 9, Some(1_700_000_000), ""), Verdict::Missing);
        assert_eq!(verdict(&dir.join("nope.jpg"), 5, None, ""), Verdict::Missing);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
