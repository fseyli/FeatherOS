//! Web file manager rooted at `files_root` (default `/DATA`).
//!
//! Every path in the API is virtual (`/Media/Movies`) and resolved against the
//! root with symlinks canonicalised, so nothing outside the root can be read or
//! written — not through `..`, absolute paths or symbolic links.

use std::{
    io::ErrorKind,
    path::{Component, Path, PathBuf},
    process::Stdio,
    time::UNIX_EPOCH,
};

use axum::{
    Json,
    body::{Body, Bytes},
    extract::{Query, Request, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{io::AsyncWriteExt, process::Command};
use tokio_util::io::ReaderStream;
use tower::ServiceExt;
use tower_http::services::ServeFile;

use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    state::AppState,
    sys,
};

/// Largest upload chunk accepted per request.
pub const MAX_CHUNK: usize = 16 * 1024 * 1024;
const PARTIAL_SUFFIX: &str = ".feather-part";
// Permit self-contained media containers. Playlist and manifest demuxers can
// open additional paths even when network protocols are disabled.
const MEDIA_DEMUXERS: &str = "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,avi,mpeg,mpegts,ogg,mp3,flac,wav,aac,aiff,asf,ape,dsf,iff,flv";

// ---------------------------------------------------------------------------
// Path resolution
// ---------------------------------------------------------------------------

pub struct Root(PathBuf);

impl Root {
    pub fn open(state: &AppState) -> ApiResult<Self> {
        std::fs::canonicalize(&state.cfg.files_root)
            .map(Self)
            .map_err(|_| AppError::Unavailable(format!("{} does not exist on this server", state.cfg.files_root.display())))
    }

    /// The real path of an existing file or folder.
    pub fn existing(&self, virtual_path: &str) -> ApiResult<PathBuf> {
        let joined = self.join(virtual_path)?;
        let real = std::fs::canonicalize(&joined).map_err(|_| AppError::NotFound)?;
        if !real.starts_with(&self.0) {
            return Err(AppError::Forbidden("that location is outside the file manager".into()));
        }
        feather_core::volumes::require(&real,false)?;
        Ok(real)
    }

    /// The real path for a new entry `name` inside an existing folder.
    pub fn child(&self, folder: &str, name: &str) -> ApiResult<PathBuf> {
        check_name(name)?;
        let dir = self.existing(folder)?;
        if !dir.is_dir() {
            return Err(AppError::BadRequest("the destination is not a folder".into()));
        }
        feather_core::volumes::require(&dir.join(name),false)?;
        Ok(dir.join(name))
    }

    fn join(&self, virtual_path: &str) -> ApiResult<PathBuf> {
        let mut path = self.0.clone();
        for component in Path::new(virtual_path.trim_start_matches('/')).components() {
            match component {
                Component::Normal(part) => path.push(part),
                Component::CurDir => {}
                _ => return Err(AppError::BadRequest("invalid path".into())),
            }
        }
        Ok(path)
    }

    pub fn to_virtual(&self, real: &Path) -> String {
        let rel = real.strip_prefix(&self.0).unwrap_or(real);
        let text = rel.to_string_lossy().replace('\\', "/");
        format!("/{}", text.trim_start_matches('/'))
    }

    fn is_root(&self, real: &Path) -> bool {
        real == self.0
    }
}

pub fn check_name(name: &str) -> ApiResult<()> {
    let ok = !name.is_empty()
        && name.len() <= 255
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', '\0'])
        && !name.ends_with(PARTIAL_SUFFIX);
    if ok {
        Ok(())
    } else {
        Err(AppError::BadRequest(format!("`{name}` is not a valid file name")))
    }
}

/// `name`, or `name (2).ext`, `name (3).ext`, … — whichever is free.
fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let candidate = dir.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_owned(), format!(".{e}")),
        _ => (name.to_owned(), String::new()),
    };
    (2..10_000)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
        .unwrap_or(candidate)
}

// ---------------------------------------------------------------------------
// Listing
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    name: String,
    path: String,
    /// dir, file or link.
    kind: &'static str,
    size: u64,
    modified: u64,
    mode: Option<String>,
    mime: Option<String>,
}

fn describe(root: &Root, path: &Path) -> Option<Entry> {
    let link = std::fs::symlink_metadata(path).ok()?;
    let meta = std::fs::metadata(path).ok().unwrap_or_else(|| link.clone());
    let name = path.file_name()?.to_string_lossy().into_owned();
    let kind = if meta.is_dir() {
        "dir"
    } else if link.file_type().is_symlink() && !meta.is_file() {
        "link"
    } else {
        "file"
    };
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        Some(format!("{:03o}", meta.permissions().mode() & 0o777))
    };
    #[cfg(not(unix))]
    let mode = None;
    Some(Entry {
        path: root.to_virtual(path),
        mime: (kind == "file").then(|| mime_guess::from_path(path).first_raw().map(str::to_owned)).flatten(),
        size: if kind == "file" { meta.len() } else { 0 },
        modified: meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0),
        kind,
        mode,
        name,
    })
}

#[derive(Deserialize)]
pub struct PathQuery {
    #[serde(default = "slash")]
    path: String,
    #[serde(default)]
    hidden: bool,
}

fn slash() -> String {
    "/".into()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    path: String,
    parent: Option<String>,
    entries: Vec<Entry>,
    total: u64,
    available: u64,
}

/// `GET /api/files/list?path=&hidden=`
pub async fn list(user: AuthUser, State(state): State<AppState>, Query(query): Query<PathQuery>) -> ApiResult<Json<Listing>> {
    let root = Root::open(&state)?;
    let access = super::access::Access::for_user(&state, &user).await?;
    let dir = root.existing(&query.path)?;
    if dir != root.0 && !access.permits(&dir,true) { return Err(AppError::NotFound); }
    if !dir.is_dir() {
        return Err(AppError::BadRequest("not a folder".into()));
    }
    let show_hidden = query.hidden;
    let (entries, (total, available)) = tokio::task::spawn_blocking(move || {
        let mut entries: Vec<Entry> = std::fs::read_dir(&dir)
            .map(|rd| {
                rd.filter_map(Result::ok)
                    .filter(|e| {
                        let name = e.file_name().to_string_lossy().into_owned();
                        access.permits(&e.path(),true) && !name.ends_with(PARTIAL_SUFFIX) && (show_hidden || !name.starts_with('.'))
                    })
                    .filter_map(|e| describe(&root, &e.path()))
                    .collect()
            })
            .unwrap_or_default();
        entries.sort_by(|a, b| (a.kind != "dir").cmp(&(b.kind != "dir")).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        (entries, space(&dir))
    })
    .await
    .map_err(|e| AppError::Internal(e.into()))?;

    let parent = (!query.path.trim_matches('/').is_empty()).then(|| {
        let trimmed = query.path.trim_end_matches('/');
        match trimmed.rfind('/') {
            Some(0) | None => "/".to_owned(),
            Some(i) => trimmed[..i].to_owned(),
        }
    });
    Ok(Json(Listing { path: format!("/{}", query.path.trim_matches('/')), parent, entries, total, available }))
}

/// Capacity of the filesystem holding `path` (best match among mounted disks).
fn space(path: &Path) -> (u64, u64) {
    let disks = sysinfo::Disks::new_with_refreshed_list();
    disks
        .list()
        .iter()
        .filter(|d| path.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().as_os_str().len())
        .map(|d| (d.total_space(), d.available_space()))
        .unwrap_or((0, 0))
}

// ---------------------------------------------------------------------------
// Changes
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct NewFolder {
    path: String,
    name: String,
}

/// `POST /api/files/mkdir`
pub async fn mkdir(user: AuthUser, State(state): State<AppState>, Json(body): Json<NewFolder>) -> ApiResult<StatusCode> {
    user.require_admin()?;
    let target = Root::open(&state)?.child(&body.path, body.name.trim())?;
    tokio::fs::create_dir(&target).await.map_err(|e| match e.kind() {
        ErrorKind::AlreadyExists => AppError::Conflict("a file or folder with that name already exists".into()),
        _ => AppError::from(e),
    })?;
    Ok(StatusCode::CREATED)
}

#[derive(Deserialize)]
pub struct Rename {
    path: String,
    name: String,
}

/// `POST /api/files/rename`
pub async fn rename(user: AuthUser, State(state): State<AppState>, Json(body): Json<Rename>) -> ApiResult<StatusCode> {
    user.require_admin()?;
    let root = Root::open(&state)?;
    let source = root.existing(&body.path)?;
    if root.is_root(&source) {
        return Err(AppError::BadRequest("the root folder cannot be renamed".into()));
    }
    let name = body.name.trim();
    check_name(name)?;
    let target = source.parent().ok_or(AppError::NotFound)?.join(name);
    if target.exists() {
        return Err(AppError::Conflict("a file or folder with that name already exists".into()));
    }
    super::sync::remember_deletion(&state, &root.to_virtual(&source)).await?;
    tokio::fs::rename(&source, &target).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct Transfer {
    paths: Vec<String>,
    destination: String,
    #[serde(default)]
    copy: bool,
}

fn copy_recursive(from: &Path, to: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(from)?;
    if meta.file_type().is_symlink() {
        return Ok(()); // links are not followed or copied
    }
    if meta.is_dir() {
        std::fs::create_dir(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_recursive(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

/// `POST /api/files/transfer` — move or copy into a folder. Name clashes get a
/// numbered name rather than overwriting anything.
pub async fn transfer(user: AuthUser, State(state): State<AppState>, Json(body): Json<Transfer>) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let root = Root::open(&state)?;
    let dest = root.existing(&body.destination)?;
    if !dest.is_dir() {
        return Err(AppError::BadRequest("the destination is not a folder".into()));
    }
    let mut sources = Vec::new();
    for p in &body.paths {
        let src = root.existing(p)?;
        if root.is_root(&src) {
            return Err(AppError::BadRequest("the root folder cannot be moved".into()));
        }
        if dest.starts_with(&src) {
            return Err(AppError::BadRequest("a folder cannot be moved into itself".into()));
        }
        if !body.copy && src.parent() != Some(dest.as_path()) {
            super::sync::remember_deletion(&state, &root.to_virtual(&src)).await?;
        }
        sources.push(src);
    }
    let copy = body.copy;
    let done = tokio::task::spawn_blocking(move || -> std::io::Result<usize> {
        let mut count = 0;
        for src in sources {
            let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if !copy && src.parent() == Some(dest.as_path()) {
                continue;
            }
            let target = unique_path(&dest, &name);
            if copy {
                copy_recursive(&src, &target)?;
            } else if let Err(err) = std::fs::rename(&src, &target) {
                // Different filesystem (e.g. another pool): copy, then remove.
                if err.raw_os_error() == Some(18) || err.kind() == ErrorKind::CrossesDevices {
                    copy_recursive(&src, &target)?;
                    if src.is_dir() { std::fs::remove_dir_all(&src)? } else { std::fs::remove_file(&src)? }
                } else {
                    return Err(err);
                }
            }
            count += 1;
        }
        Ok(count)
    })
    .await
    .map_err(|e| AppError::Internal(e.into()))??;
    db::audit(&state.db, Some(&user.username), if body.copy { "files.copy" } else { "files.move" }, Some(&format!("{} item(s) to {}", done, body.destination)), None).await;
    Ok(Json(json!({ "count": done })))
}

#[derive(Deserialize)]
pub struct Paths {
    paths: Vec<String>,
}

/// `POST /api/files/delete` — permanent.
pub async fn delete(user: AuthUser, State(state): State<AppState>, Json(body): Json<Paths>) -> ApiResult<StatusCode> {
    user.require_admin()?;
    let root = Root::open(&state)?;
    let mut targets = Vec::new();
    for p in &body.paths {
        let real = root.existing(p)?;
        if root.is_root(&real) || real.parent().is_some_and(|parent| root.is_root(parent)) && is_protected(&real) {
            return Err(AppError::BadRequest(format!("{p} is a system folder and cannot be deleted")));
        }
        targets.push(real);
    }
    for t in &targets {
        super::sync::remember_deletion(&state, &root.to_virtual(t)).await?;
        if t.is_dir() {
            tokio::fs::remove_dir_all(t).await?;
        } else {
            tokio::fs::remove_file(t).await?;
        }
    }
    db::audit(&state.db, Some(&user.username), "files.delete", Some(&body.paths.join(", ")), None).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Top-level folders other parts of Feather depend on.
fn is_protected(path: &Path) -> bool {
    matches!(path.file_name().and_then(|n| n.to_str()), Some("AppData"))
}

#[derive(Deserialize)]
pub struct Chmod {
    path: String,
    /// Octal permissions, e.g. "755".
    mode: String,
    #[serde(default)]
    recursive: bool,
}

/// `POST /api/files/chmod`
pub async fn chmod(user: AuthUser, State(state): State<AppState>, Json(body): Json<Chmod>) -> ApiResult<StatusCode> {
    user.require_admin()?;
    let mode = u32::from_str_radix(&body.mode, 8)
        .ok()
        .filter(|m| *m <= 0o777 && body.mode.len() == 3)
        .ok_or_else(|| AppError::BadRequest("permissions are three octal digits, e.g. 755".into()))?;
    let target = Root::open(&state)?.existing(&body.path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let recursive = body.recursive;
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            fn apply(p: &Path, mode: u32, recursive: bool) -> std::io::Result<()> {
                let meta = std::fs::symlink_metadata(p)?;
                if meta.file_type().is_symlink() {
                    return Ok(());
                }
                std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode))?;
                if recursive && meta.is_dir() {
                    for e in std::fs::read_dir(p)? {
                        apply(&e?.path(), mode, true)?;
                    }
                }
                Ok(())
            }
            apply(&target, mode, recursive)
        })
        .await
        .map_err(|e| AppError::Internal(e.into()))??;
        db::audit(&state.db, Some(&user.username), "files.chmod", Some(&format!("{} {}", body.path, body.mode)), None).await;
        Ok(StatusCode::NO_CONTENT)
    }
    #[cfg(not(unix))]
    {
        let _ = (target, mode, state, body.recursive);
        Err(AppError::Unavailable("permissions can only be changed on Linux".into()))
    }
}

// ---------------------------------------------------------------------------
// Archives
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct Extract {
    path: String,
}

fn archive_kind(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".zip") {
        Some("zip")
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        Some("tgz")
    } else if lower.ends_with(".tar") {
        Some("tar")
    } else {
        None
    }
}

fn archive_stem(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    for ext in [".tar.gz", ".tgz", ".tar", ".zip"] {
        if lower.ends_with(ext) {
            return &name[..name.len() - ext.len()];
        }
    }
    name
}

/// Extract an archive safely: entries escaping the folder and links are skipped.
pub fn extract_archive(archive: &Path, dest: &Path) -> Result<usize, String> {
    let name = archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let mut count = 0;
    match archive_kind(&name).ok_or("unsupported archive type")? {
        "zip" => {
            let file = std::fs::File::open(archive).map_err(|e| e.to_string())?;
            let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("not a valid zip file: {e}"))?;
            for i in 0..zip.len() {
                let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
                if entry.is_symlink() {
                    continue;
                }
                let Some(rel) = entry.enclosed_name() else { continue };
                if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
                    continue;
                }
                let target = dest.join(rel);
                if entry.is_dir() {
                    std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
                    continue;
                }
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                let mut out = std::fs::File::create(&target).map_err(|e| e.to_string())?;
                std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
                count += 1;
            }
        }
        kind => {
            let file = std::fs::File::open(archive).map_err(|e| e.to_string())?;
            let reader: Box<dyn std::io::Read> = if kind == "tgz" { Box::new(flate2::read::GzDecoder::new(file)) } else { Box::new(file) };
            let mut tar = tar::Archive::new(reader);
            tar.set_preserve_permissions(false);
            tar.set_unpack_xattrs(false);
            for entry in tar.entries().map_err(|e| format!("not a valid tar file: {e}"))? {
                let mut entry = entry.map_err(|e| e.to_string())?;
                let kind = entry.header().entry_type();
                if kind.is_symlink() || kind.is_hard_link() {
                    continue;
                }
                // unpack_in refuses paths that would land outside `dest`.
                if entry.unpack_in(dest).map_err(|e| e.to_string())? && kind.is_file() {
                    count += 1;
                }
            }
        }
    }
    Ok(count)
}

/// `POST /api/files/extract` — into a new folder named after the archive.
pub async fn extract(user: AuthUser, State(state): State<AppState>, Json(body): Json<Extract>) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let root = Root::open(&state)?;
    let archive = root.existing(&body.path)?;
    let name = archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if archive_kind(&name).is_none() {
        return Err(AppError::BadRequest("only .zip, .tar and .tar.gz archives can be extracted".into()));
    }
    let dest = unique_path(archive.parent().ok_or(AppError::NotFound)?, archive_stem(&name));
    let dest_for_task = dest.clone();
    let count = tokio::task::spawn_blocking(move || extract_archive(&archive, &dest_for_task))
        .await
        .map_err(|e| AppError::Internal(e.into()))?
        .map_err(AppError::BadRequest)?;
    db::audit(&state.db, Some(&user.username), "files.extract", Some(&body.path), None).await;
    Ok(Json(json!({ "folder": root.to_virtual(&dest), "files": count })))
}

// ---------------------------------------------------------------------------
// Upload (chunked, resumable)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct UploadQuery {
    /// Destination folder.
    path: String,
    name: String,
    #[serde(default)]
    offset: u64,
    total: Option<u64>,
}

pub(crate) fn partial_path(dir_target: &Path) -> PathBuf {
    let name = dir_target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    dir_target.with_file_name(format!(".{name}{PARTIAL_SUFFIX}"))
}

/// `GET /api/files/upload?path=&name=` — bytes already received, for resuming.
pub async fn upload_status(user: AuthUser, State(state): State<AppState>, Query(q): Query<UploadQuery>) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let target = Root::open(&state)?.child(&q.path, &q.name)?;
    let received = tokio::fs::metadata(partial_path(&target)).await.map(|m| m.len()).unwrap_or(0);
    Ok(Json(json!({ "received": received, "exists": target.exists() })))
}

/// `PUT /api/files/upload?path=&name=&offset=&total=` — body is the next chunk.
/// The file appears under its real name once `total` bytes have arrived.
pub async fn upload_chunk(
    user: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<UploadQuery>,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let total = q.total.ok_or_else(|| AppError::BadRequest("total size is required".into()))?;
    let root = Root::open(&state)?;
    let target = root.child(&q.path, q.name.trim())?;
    let _guard = state.lock_stack(&format!("__sync_{}", target.display()))?;
    let (received, finished) = append_chunk(&target, q.offset, total, &body).await?;
    if let Some(final_path) = finished {
        db::audit(&state.db, Some(&user.username), "files.upload", Some(&root.to_virtual(&final_path)), None).await;
        return Ok(Json(json!({ "received": received, "done": true, "path": root.to_virtual(&final_path) })));
    }
    Ok(Json(json!({ "received": received, "done": false })))
}

/// Appends one chunk of a resumable upload to `.<name>.feather-part`. When all
/// `total` bytes are there the file takes its real name (or a free variant of
/// it) and its final path is returned.
pub(crate) async fn append_chunk(target: &Path, offset: u64, total: u64, body: &[u8]) -> ApiResult<(u64, Option<PathBuf>)> {
    let partial = partial_path(target);
    let current = tokio::fs::metadata(&partial).await.map(|m| m.len()).unwrap_or(0);
    if offset != current {
        return Err(AppError::Conflict(format!("expected offset {current}")));
    }
    if offset > total || body.len() as u64 > total - offset {
        return Err(AppError::BadRequest("chunk goes past the declared size".into()));
    }
    feather_core::durable::reserve(target, body.len() as u64)?;
    let mut file = tokio::fs::OpenOptions::new().create(true).append(true).open(&partial).await?;
    file.write_all(body).await?;
    file.flush().await?;
    file.sync_all().await?;
    drop(file);
    if offset == 0 { feather_core::durable::sync_dir(target.parent().unwrap()).await?; }
    let received = offset + body.len() as u64;
    if received < total {
        return Ok((received, None));
    }
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let final_path = if target.exists() { unique_path(target.parent().unwrap_or(target), &name) } else { target.to_path_buf() };
    tokio::fs::rename(&partial, &final_path).await?;
    feather_core::durable::sync_dir(final_path.parent().unwrap()).await?;
    Ok((received, Some(final_path)))
}

// ---------------------------------------------------------------------------
// Download and media
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct DownloadQuery {
    path: String,
    #[serde(default)]
    inline: bool,
}

/// `GET /api/files/download?path=&inline=` — supports Range requests, so
/// browsers can seek in videos and resume downloads.
pub async fn download(
    user: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<DownloadQuery>,
    request: Request,
) -> ApiResult<Response> {
    let file = Root::open(&state)?.existing(&q.path)?;
    super::access::Access::for_user(&state, &user).await?.check(&file)?;
    serve_file(file, q.inline, request).await
}

pub(super) async fn serve_file(file: PathBuf, inline: bool, request: Request) -> ApiResult<Response> {
    if !file.is_file() {
        return Err(AppError::BadRequest("only files can be downloaded".into()));
    }
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "download".into());
    let mut response = match ServeFile::new(&file).oneshot(request).await {
        Ok(response) => response.into_response(),
        Err(never) => match never {},
    };
    let ascii: String = name.chars().map(|c| if c.is_ascii_graphic() && c != '"' || c == ' ' { c } else { '_' }).collect();
    let encoded: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let disposition = format!(
        "{}; filename=\"{ascii}\"; filename*=UTF-8''{encoded}",
        if inline { "inline" } else { "attachment" }
    );
    if let Ok(value) = HeaderValue::from_str(&disposition) {
        response.headers_mut().insert(header::CONTENT_DISPOSITION, value);
    }
    // Previews of user files must not run as scripts on Feather's origin.
    response.headers_mut().insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("sandbox; default-src 'none'; img-src 'self'; media-src 'self'"));
    Ok(response)
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    duration: Option<f64>,
    container: Option<String>,
    video_codec: Option<String>,
    audio_codec: Option<String>,
    width: Option<u64>,
    height: Option<u64>,
    /// Plays natively in browsers; otherwise use the transcoding stream.
    direct_play: bool,
    #[serde(skip)]
    pix_fmt: Option<String>,
}

pub(super) async fn probe_file(path: &Path) -> ApiResult<Probe> {
    let out = sys::run_ok(
        "ffprobe",
        [OsArg::s("-v"), OsArg::s("error"), OsArg::s("-protocol_whitelist"), OsArg::s("file"), OsArg::s("-format_whitelist"), OsArg::s(MEDIA_DEMUXERS), OsArg::s("-print_format"), OsArg::s("json"), OsArg::s("-show_format"), OsArg::s("-show_streams"), OsArg::p(path)],
        sys::SHORT,
    )
    .await?;
    let v: Value = serde_json::from_str(&out).map_err(|e| AppError::Internal(e.into()))?;
    let streams = v.get("streams").and_then(Value::as_array).cloned().unwrap_or_default();
    let video = streams.iter().find(|s| s.get("codec_type").and_then(Value::as_str) == Some("video") && s.pointer("/disposition/attached_pic").and_then(Value::as_u64) != Some(1));
    let audio = streams.iter().find(|s| s.get("codec_type").and_then(Value::as_str) == Some("audio"));
    let str_of = |s: Option<&Value>, k: &str| s.and_then(|s| s.get(k)).and_then(Value::as_str).map(str::to_owned);
    let mut probe = Probe {
        duration: v.pointer("/format/duration").and_then(Value::as_str).and_then(|d| d.parse().ok()),
        container: v.pointer("/format/format_name").and_then(Value::as_str).map(str::to_owned),
        video_codec: str_of(video, "codec_name"),
        audio_codec: str_of(audio, "codec_name"),
        width: video.and_then(|s| s.get("width")).and_then(Value::as_u64),
        height: video.and_then(|s| s.get("height")).and_then(Value::as_u64),
        pix_fmt: str_of(video, "pix_fmt"),
        direct_play: false,
    };
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let video_ok = probe.video_codec.as_deref().is_none_or(|c| matches!(c, "h264" | "vp8" | "vp9" | "av1"));
    let audio_ok = probe.audio_codec.as_deref().is_none_or(|c| matches!(c, "aac" | "mp3" | "opus" | "vorbis" | "flac"));
    probe.direct_play = video_ok && audio_ok && matches!(ext.as_str(), "mp4" | "m4v" | "webm" | "mov" | "mp3" | "m4a" | "ogg" | "opus" | "flac" | "wav");
    Ok(probe)
}

/// Mixed string/path arguments for commands.
enum OsArg<'a> {
    S(&'a str),
    P(&'a Path),
}

impl<'a> OsArg<'a> {
    fn s(s: &'a str) -> Self {
        Self::S(s)
    }
    fn p(p: &'a Path) -> Self {
        Self::P(p)
    }
}

impl AsRef<std::ffi::OsStr> for OsArg<'_> {
    fn as_ref(&self) -> &std::ffi::OsStr {
        match self {
            Self::S(s) => s.as_ref(),
            Self::P(p) => p.as_os_str(),
        }
    }
}

/// `GET /api/files/probe?path=` — codecs and whether the browser can play it directly.
pub async fn probe(user: AuthUser, State(state): State<AppState>, Query(q): Query<DownloadQuery>) -> ApiResult<Json<Probe>> {
    let file = Root::open(&state)?.existing(&q.path)?;
    super::access::Access::for_user(&state, &user).await?.check(&file)?;
    Ok(Json(probe_file(&file).await?))
}

#[derive(Deserialize)]
pub struct StreamQuery {
    path: String,
    /// Start position in seconds; seeking reloads the stream from there.
    #[serde(default)]
    start: f64,
}

/// `GET /api/files/stream?path=&start=` — on-the-fly MP4 (H.264/AAC) for
/// formats browsers cannot play (MKV, HEVC, DTS…). H.264 video is passed
/// through untouched; everything else is re-encoded.
pub async fn stream(user: AuthUser, State(state): State<AppState>, Query(q): Query<StreamQuery>) -> ApiResult<Response> {
    let file = Root::open(&state)?.existing(&q.path)?;
    super::access::Access::for_user(&state, &user).await?.check(&file)?;
    transcode_file(&state, file, q.start).await
}

pub(super) async fn transcode_file(state: &AppState, file: PathBuf, start: f64) -> ApiResult<Response> {
    let slot = state.media_transcode.clone().try_acquire_owned()
        .map_err(|_| AppError::Unavailable("all transcoding slots are busy".into()))?;
    let info = probe_file(&file).await?;
    let copy_video = info.video_codec.as_deref() == Some("h264") && info.pix_fmt.as_deref().is_none_or(|p| p == "yuv420p");
    let start = if start.is_finite() { start.max(0.0) } else { 0.0 };
    // Use a proven hardware encoder when one exists; fall back to software if it fails to start.
    let hw = if copy_video || info.video_codec.is_none() {
        None
    } else {
        let preference = state.media.settings().hwaccel;
        state.media.hw.lock().await.as_ref().and_then(|r| r.pick(&preference))
    };
    let attempts: Vec<Option<crate::media::hw::Api>> = match hw { Some(api) => vec![Some(api), None], None => vec![None] };
    let mut last_err = None;
    for api in attempts {
        match start_transcode(&file, start, copy_video, api).await {
            Ok((first, reader, child)) => {
                if let Some(api) = api {
                    tracing::debug!(encoder = api.key(), "hardware transcode started");
                }
                let body = futures_util::stream::once(async { Ok(first) }).chain(futures_util::stream::unfold(
                    (reader, child, slot), |(mut reader, child, slot)| async move {
                        reader.next().await.map(|chunk| (chunk, (reader, child, slot)))
                    },
                ));
                let mut response = Response::new(Body::from_stream(body));
                response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("video/mp4"));
                response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                return Ok(response);
            }
            Err(err) => {
                if let Some(api) = api {
                    tracing::warn!(encoder = api.key(), error = %err, "hardware transcode failed; using software");
                }
                last_err = Some(err);
            }
        }
    }
    Err(last_err.unwrap_or_else(|| AppError::BadRequest("FFmpeg could not convert this media".into())))
}

type Started = (axum::body::Bytes, ReaderStream<tokio::process::ChildStdout>, tokio::process::Child);

async fn start_transcode(file: &Path, start: f64, copy_video: bool, hw: Option<crate::media::hw::Api>) -> ApiResult<Started> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-protocol_whitelist", "file,pipe", "-format_whitelist", MEDIA_DEMUXERS]);
    if let Some(api) = hw {
        cmd.args(crate::media::hw::input_args(api));
    }
    cmd.args(["-ss", &format!("{start:.3}"), "-i"])
        .arg(file)
        .args(["-map", "0:v:0?", "-map", "0:a:0?", "-sn"]);
    let scale = "scale='min(1920,iw)':-2";
    if copy_video {
        cmd.args(["-c:v", "copy"]);
    } else if let Some(api) = hw {
        cmd.args(crate::media::hw::encode_args(api, scale));
    } else {
        cmd.args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-pix_fmt", "yuv420p", "-vf", scale]);
    }
    cmd.args(["-c:a", "aac", "-b:a", "160k", "-ac", "2", "-movflags", "frag_keyframe+empty_moov+default_base_moof", "-f", "mp4", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| match e.kind() {
        ErrorKind::NotFound => AppError::Unavailable("ffmpeg is not installed on this server (install ffmpeg)".into()),
        _ => AppError::Internal(e.into()),
    })?;
    let stdout = child.stdout.take().ok_or_else(|| AppError::Internal(anyhow::anyhow!("no ffmpeg output")))?;
    // The child lives inside the stream: when the browser goes away the
    // response is dropped and ffmpeg is killed.
    let mut reader = ReaderStream::new(stdout);
    let first = tokio::time::timeout(sys::SHORT, reader.next()).await
        .map_err(|_| AppError::Unavailable("the stream did not start in time".into()))?
        .transpose()?
        .ok_or_else(|| AppError::BadRequest("FFmpeg could not convert this media".into()))?;
    Ok((first, reader, child))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("feather-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::canonicalize(dir).unwrap()
    }

    #[test]
    fn paths_stay_inside_the_root() {
        let base = temp("root");
        std::fs::create_dir_all(base.join("data/Media")).unwrap();
        std::fs::write(base.join("secret.txt"), "x").unwrap();
        let root = Root(base.join("data"));
        assert!(root.existing("/Media").is_ok());
        assert!(root.existing("Media/").is_ok());
        assert!(root.existing("/").is_ok());
        assert!(root.existing("/../secret.txt").is_err());
        assert!(root.existing("/Media/../../secret.txt").is_err());
        assert!(root.existing("/missing").is_err());
        assert!(root.child("/Media", "new.txt").is_ok());
        assert!(root.child("/Media", "../x").is_err());
        assert!(root.child("/Media", "..").is_err());
        assert_eq!(root.to_virtual(&base.join("data/Media")), "/Media");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&base, base.join("data/escape")).unwrap();
            assert!(root.existing("/escape/secret.txt").is_err());
        }
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn unique_names() {
        let dir = temp("unique");
        std::fs::write(dir.join("a.txt"), "1").unwrap();
        std::fs::write(dir.join("a (2).txt"), "1").unwrap();
        assert_eq!(unique_path(&dir, "a.txt").file_name().unwrap(), "a (3).txt");
        assert_eq!(unique_path(&dir, "b.txt").file_name().unwrap(), "b.txt");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn archives_extract_safely() {
        use std::io::Write;
        let dir = temp("archive");
        let zip_path = dir.join("photos.zip");
        {
            let mut w = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            w.start_file("album/one.jpg", opts).unwrap();
            w.write_all(b"jpg").unwrap();
            w.start_file("../../evil.txt", opts).unwrap();
            w.write_all(b"x").unwrap();
            w.finish().unwrap();
        }
        let out = dir.join("photos");
        assert_eq!(extract_archive(&zip_path, &out).unwrap(), 1);
        assert!(out.join("album/one.jpg").is_file());
        assert!(!dir.join("evil.txt").exists());

        let tar_path = dir.join("docs.tar.gz");
        {
            let gz = flate2::write::GzEncoder::new(std::fs::File::create(&tar_path).unwrap(), flate2::Compression::fast());
            let mut builder = tar::Builder::new(gz);
            let mut header = tar::Header::new_gnu();
            header.set_size(5);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, "docs/readme.md", &b"hello"[..]).unwrap();
            builder.into_inner().unwrap().finish().unwrap();
        }
        assert_eq!(archive_stem("docs.tar.gz"), "docs");
        let out = dir.join("docs");
        assert_eq!(extract_archive(&tar_path, &out).unwrap(), 1);
        assert_eq!(std::fs::read_to_string(out.join("docs/readme.md")).unwrap(), "hello");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn names() {
        assert!(check_name("holiday.jpg").is_ok());
        assert!(check_name("a/b").is_err());
        assert!(check_name("..").is_err());
        assert!(check_name("x.feather-part").is_err());
    }
}
