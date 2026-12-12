//! Cloud & package self-update API for Feather OS (`feather-daemon` + embedded Web UI,
//! `feather-agent`, and `feather` CLI).
//!
//! Supports:
//! - GitHub Releases (`owner/repo` + `stable`/`beta` channel + automatic SHA256SUMS resolution)
//! - Custom HTTPS `manifest.json` feeds (Cloudflare R2, self-hosted, or private LAN dev server)
//! - Direct `.tar.gz` URL install or browser package upload
//! - Atomic root-agent swap + automatic 25-second health-check rollback + one-click manual rollback

use std::{
    net::SocketAddr,
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json,
    body::Bytes,
    extract::{ConnectInfo, Query, State, WebSocketUpgrade, ws::Message},
    response::Response,
};
use feather_core::{
    protocol::{Event, Op},
    self_update::{
        self, CloudRelease, INCOMING_DIR, SelfUpdateHostStatus, host_arch, is_newer_version,
        parse_custom_manifest_json, parse_github_releases_json, parse_sha256sums_for_asset,
        validate_archive_path, validate_github_repo, validate_sha256, validate_update_url,
    },
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::{io::AsyncWriteExt, sync::mpsc};

use super::stacks::RunEvent;
use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    state::{AppState, StackGuard},
    sys,
};

/// Maximum update archive size (150 MiB — typical Feather OS bundle is ~22–30 MiB).
pub const MAX_UPDATE_ARCHIVE: usize = 150 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CloudUpdateConfig {
    /// `"github"` or `"manifest"`
    pub source_type: String,
    /// GitHub `owner/repo` (used when `source_type == "github"`)
    pub github_repo: String,
    /// Custom HTTPS `manifest.json` URL (used when `source_type == "manifest"`)
    pub manifest_url: String,
    /// `"stable"` or `"beta"`
    pub channel: String,
    pub auto_check: bool,
}

impl Default for CloudUpdateConfig {
    fn default() -> Self {
        Self {
            source_type: "github".into(),
            github_repo: String::new(),
            manifest_url: String::new(),
            channel: "stable".into(),
            auto_check: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CloudCheckResult {
    pub checked_at: u64,
    pub current_version: String,
    pub update_available: bool,
    #[schema(value_type=Option<Object>)]
    pub latest: Option<CloudRelease>,
    pub message: Option<String>,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CloudUpdateOverview {
    pub current_version: String,
    pub arch: String,
    pub config: CloudUpdateConfig,
    #[schema(value_type=Object)]
    pub host: SelfUpdateHostStatus,
    pub last_check: Option<CloudCheckResult>,
}

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// `GET /api/v1/system/cloud-update`
#[utoipa::path(get, path = "/api/v1/system/cloud-update", tag = "system",
    responses((status = 200, body = CloudUpdateOverview), (status = 401, description = "Unauthenticated"), (status = 403, description = "Insufficient permission")))]
pub async fn overview(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<CloudUpdateOverview>> {
    user.require_admin()?;
    let config = load_config(&state.db).await?;
    let last_check = load_last_check(&state.db).await?;
    let host_val = sys::agent()?.action(Op::FeatherUpdateStatus).await?;
    let host: SelfUpdateHostStatus =
        serde_json::from_value(host_val).map_err(|e| AppError::Internal(e.into()))?;

    Ok(Json(CloudUpdateOverview {
        current_version: env!("CARGO_PKG_VERSION").into(),
        arch: host_arch().into(),
        config,
        host,
        last_check,
    }))
}

/// `PUT /api/v1/system/cloud-update/config`
pub async fn save_config(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(mut body): Json<CloudUpdateConfig>,
) -> ApiResult<Json<CloudUpdateConfig>> {
    user.require_admin()?;
    if !matches!(body.source_type.as_str(), "github" | "manifest") {
        return Err(AppError::BadRequest("sourceType must be `github` or `manifest`".into()));
    }
    if !matches!(body.channel.as_str(), "stable" | "beta") {
        return Err(AppError::BadRequest("channel must be `stable` or `beta`".into()));
    }
    body.github_repo = body.github_repo.trim().to_owned();
    body.manifest_url = body.manifest_url.trim().to_owned();

    if !body.github_repo.is_empty() {
        body.github_repo = validate_github_repo(&body.github_repo)?;
    }
    if !body.manifest_url.is_empty() {
        body.manifest_url = validate_update_url(&body.manifest_url)?;
    }
    if body.source_type == "github" && body.github_repo.is_empty() {
        return Err(AppError::BadRequest("Enter a GitHub repository in `owner/repo` format".into()));
    }
    if body.source_type == "manifest" && body.manifest_url.is_empty() {
        return Err(AppError::BadRequest("Enter an HTTPS manifest.json URL".into()));
    }

    let raw = serde_json::to_string(&body).map_err(|e| AppError::Internal(e.into()))?;
    sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES ('cloud_update_config', ?)")
        .bind(&raw)
        .execute(&state.db)
        .await?;
    db::audit(
        &state.db,
        Some(&user.username),
        "system.cloud_update_config",
        Some(&format!("source={} channel={}", body.source_type, body.channel)),
        Some(addr.ip()),
    )
    .await;
    Ok(Json(body))
}

/// `POST /api/v1/system/cloud-update/check`
#[utoipa::path(post, path = "/api/v1/system/cloud-update/check", tag = "system",
    responses((status = 200, body = CloudCheckResult), (status = 401, description = "Unauthenticated"), (status = 403, description = "Insufficient permission")))]
pub async fn check_now(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
) -> ApiResult<Json<CloudCheckResult>> {
    user.require_admin()?;
    let cfg = load_config(&state.db).await?;
    let current = env!("CARGO_PKG_VERSION").to_owned();
    let arch = host_arch();

    let mut latest = match cfg.source_type.as_str() {
        "github" => {
            if cfg.github_repo.trim().is_empty() {
                return Err(AppError::BadRequest(
                    "Set a GitHub repository (`owner/repo`) or switch to a custom manifest URL first.".into(),
                ));
            }
            let repo = validate_github_repo(&cfg.github_repo)?;
            let url = format!("https://api.github.com/repos/{repo}/releases?per_page=15");
            let text = fetch_text(&state.http, &url).await?;
            parse_github_releases_json(&text, arch, &cfg.channel)?
        }
        "manifest" => {
            if cfg.manifest_url.trim().is_empty() {
                return Err(AppError::BadRequest("Set a custom manifest.json URL first.".into()));
            }
            let url = validate_update_url(&cfg.manifest_url)?;
            let text = fetch_text(&state.http, &url).await?;
            parse_custom_manifest_json(&text, arch, &cfg.channel)?
        }
        _ => return Err(AppError::BadRequest("invalid update source type".into())),
    };

    // If GitHub release includes a SHA256SUMS.txt / .sha256 sidecar asset, fetch it automatically.
    if let Some(rel) = latest.as_mut()
        && rel.sha256.is_none()
        && let Some(sum_url) = rel.sha256_url.clone()
        && let Ok(sum_text) = fetch_text(&state.http, &sum_url).await
    {
        rel.sha256 = parse_sha256sums_for_asset(&sum_text, &rel.asset_name);
    }

    let (update_available, message) = match &latest {
        Some(rel) if is_newer_version(&current, &rel.version) => (
            true,
            Some(format!("Feather OS v{} is available (running v{}).", rel.version, current)),
        ),
        Some(rel) => (
            false,
            Some(format!("You are up to date (running v{}, latest is v{}).", current, rel.version)),
        ),
        None => (
            false,
            Some(format!("No compatible `linux-{arch}` release found on the `{}` channel yet.", cfg.channel)),
        ),
    };

    let result = CloudCheckResult {
        checked_at: now_unix(),
        current_version: current,
        update_available,
        latest,
        message,
    };

    if let Ok(raw) = serde_json::to_string(&result) {
        let _ = sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES ('cloud_update_last_check', ?)")
            .bind(&raw)
            .execute(&state.db)
            .await;
    }
    db::audit(
        &state.db,
        Some(&user.username),
        "system.cloud_update_check",
        result.latest.as_ref().map(|r| r.version.as_str()),
        Some(addr.ip()),
    )
    .await;

    Ok(Json(result))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadedPackage {
    pub archive_path: String,
    pub sha256: String,
    pub size: usize,
}

/// `POST /api/v1/system/cloud-update/upload` — accepts raw `.tar.gz` bytes from the browser.
pub async fn upload_package(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    body: Bytes,
) -> ApiResult<Json<UploadedPackage>> {
    user.require_admin()?;
    if body.len() < 1024 {
        return Err(AppError::BadRequest("uploaded file is too small to be a Feather OS update archive".into()));
    }
    if body.len() > MAX_UPDATE_ARCHIVE {
        return Err(AppError::BadRequest("update archive exceeds 150 MiB limit".into()));
    }
    // Check gzip magic header (`1f 8b`)
    if body[0] != 0x1f || body[1] != 0x8b {
        return Err(AppError::BadRequest("file must be a gzip-compressed .tar.gz update package".into()));
    }

    let mut hasher = Sha256::new();
    hasher.update(&body);
    let sha256 = hex::encode(hasher.finalize());

    let dest = incoming_archive_path(&state, "upload").await?;
    tokio::fs::write(&dest, &body)
        .await
        .map_err(|e| AppError::Internal(anyhow::anyhow!("failed writing uploaded package: {e}")))?;

    let archive_path = dest.to_string_lossy().to_string();
    db::audit(
        &state.db,
        Some(&user.username),
        "system.cloud_update_upload",
        Some(&format!("bytes={} sha256={}", body.len(), &sha256[..12])),
        Some(addr.ip()),
    )
    .await;

    Ok(Json(UploadedPackage { archive_path, sha256, size: body.len() }))
}

#[derive(Deserialize)]
pub struct ApplyQuery {
    /// `"cloud"` (uses latest checked release), `"url"` (downloads `url`), or `"archive"` (uses uploaded local path)
    #[serde(default)]
    source: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    archive: String,
    #[serde(default)]
    sha256: String,
    #[serde(default)]
    version: String,
}

/// `GET /api/v1/system/cloud-update/apply` (WebSocket → persisted SQLite Job).
#[utoipa::path(get, path = "/api/v1/system/cloud-update/apply", tag = "system",
    responses((status = 101, description = "WebSocket upgrade"), (status = 401, description = "Unauthenticated"), (status = 403, description = "Insufficient permission")))]
pub async fn apply_update(
    user: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<ApplyQuery>,
    upgrade: WebSocketUpgrade,
) -> ApiResult<Response> {
    user.require_admin()?;

    let plan = match q.source.as_str() {
        "archive" => {
            let path = validate_archive_path(&q.archive)?;
            let expected_sha = if q.sha256.trim().is_empty() {
                None
            } else {
                Some(validate_sha256(&q.sha256)?)
            };
            ApplyPlan::LocalArchive {
                archive_path: path.to_string_lossy().to_string(),
                expected_sha256: expected_sha,
                target_version: q.version.trim().to_owned(),
            }
        }
        "url" => {
            let url = validate_update_url(&q.url)?;
            let expected_sha = if q.sha256.trim().is_empty() {
                None
            } else {
                Some(validate_sha256(&q.sha256)?)
            };
            ApplyPlan::DownloadUrl {
                url,
                expected_sha256: expected_sha,
                target_version: q.version.trim().to_owned(),
            }
        }
        "" | "cloud" => {
            let last = load_last_check(&state.db)
                .await?
                .and_then(|c| c.latest)
                .ok_or_else(|| AppError::BadRequest("Check for cloud updates first before installing.".into()))?;
            let url = validate_update_url(&last.asset_url)?;
            ApplyPlan::DownloadUrl {
                url,
                expected_sha256: last.sha256,
                target_version: last.version,
            }
        }
        other => return Err(AppError::BadRequest(format!("unknown update source `{other}`"))),
    };

    let audit_detail = match &plan {
        ApplyPlan::DownloadUrl { url, target_version, .. } => format!("v{target_version} {url}"),
        ApplyPlan::LocalArchive { archive_path, target_version, .. } => format!("v{target_version} {archive_path}"),
    };
    db::audit(&state.db, Some(&user.username), "system.cloud_update_apply", Some(&audit_detail), None).await;

    Ok(upgrade.on_upgrade(move |mut socket| async move {
        let started = match state.lock_stack("__feather_self_update") {
            Ok(guard) => {
                let events = stream_self_update(state.clone(), plan, guard);
                match state
                    .jobs
                    .start("system.cloud_update", "Update Feather OS", None, Some(&user.username), events)
                    .await
                {
                    Ok(id) => state.jobs.follow(&id).await.map_err(|e| e.to_string()),
                    Err(err) => Err(err.to_string()),
                }
            }
            Err(err) => Err(err.to_string()),
        };
        match started {
            Ok(Some(rx)) => super::jobs::forward(socket, rx).await,
            Ok(None) => super::close_gracefully(socket).await,
            Err(message) => {
                let ev = RunEvent::Error { message };
                let _ = socket.send(Message::Text(serde_json::to_string(&ev).unwrap_or_default().into())).await;
                super::close_gracefully(socket).await;
            }
        }
    }))
}

/// `GET /api/v1/system/cloud-update/rollback` (WebSocket → persisted SQLite Job).
#[utoipa::path(get, path = "/api/v1/system/cloud-update/rollback", tag = "system",
    responses((status = 101, description = "WebSocket upgrade"), (status = 401, description = "Unauthenticated"), (status = 403, description = "Insufficient permission")))]
pub async fn rollback_update(
    user: AuthUser,
    State(state): State<AppState>,
    upgrade: WebSocketUpgrade,
) -> ApiResult<Response> {
    user.require_admin()?;
    db::audit(&state.db, Some(&user.username), "system.cloud_update_rollback", None, None).await;

    Ok(upgrade.on_upgrade(move |mut socket| async move {
        let started = match state.lock_stack("__feather_self_update") {
            Ok(guard) => {
                let events = stream_rollback(guard);
                match state
                    .jobs
                    .start("system.cloud_rollback", "Roll back Feather OS", None, Some(&user.username), events)
                    .await
                {
                    Ok(id) => state.jobs.follow(&id).await.map_err(|e| e.to_string()),
                    Err(err) => Err(err.to_string()),
                }
            }
            Err(err) => Err(err.to_string()),
        };
        match started {
            Ok(Some(rx)) => super::jobs::forward(socket, rx).await,
            Ok(None) => super::close_gracefully(socket).await,
            Err(message) => {
                let ev = RunEvent::Error { message };
                let _ = socket.send(Message::Text(serde_json::to_string(&ev).unwrap_or_default().into())).await;
                super::close_gracefully(socket).await;
            }
        }
    }))
}

enum ApplyPlan {
    DownloadUrl {
        url: String,
        expected_sha256: Option<String>,
        target_version: String,
    },
    LocalArchive {
        archive_path: String,
        expected_sha256: Option<String>,
        target_version: String,
    },
}

fn stream_self_update(state: AppState, plan: ApplyPlan, guard: StackGuard) -> mpsc::Receiver<RunEvent> {
    let (tx, rx) = mpsc::channel(256);
    tokio::spawn(async move {
        let _guard = guard;

        let (archive_path, expected_sha256, target_version) = match plan {
            ApplyPlan::LocalArchive { archive_path, expected_sha256, target_version } => {
                let _ = tx
                    .send(RunEvent::Line { stream: "info", text: format!("Using uploaded package: {archive_path}") })
                    .await;
                (archive_path, expected_sha256, target_version)
            }
            ApplyPlan::DownloadUrl { url, expected_sha256, target_version } => {
                let _ = tx
                    .send(RunEvent::Line { stream: "info", text: format!("Downloading update package from {url}…") })
                    .await;
                match download_archive(&state, &url, expected_sha256.as_deref(), &tx).await {
                    Ok((path, computed_sha)) => {
                        let sha = expected_sha256.or(Some(computed_sha));
                        (path, sha, target_version)
                    }
                    Err(err) => {
                        let _ = tx.send(RunEvent::Error { message: err }).await;
                        return;
                    }
                }
            }
        };

        let agent = match sys::agent() {
            Ok(a) => a,
            Err(err) => {
                let _ = tx.send(RunEvent::Error { message: err.to_string() }).await;
                return;
            }
        };

        let mut events = match agent
            .call(Op::FeatherSelfUpdate { archive_path, expected_sha256, target_version })
            .await
        {
            Ok(rx) => rx,
            Err(err) => {
                let _ = tx.send(RunEvent::Error { message: err.to_string() }).await;
                return;
            }
        };
        forward_agent_events(&mut events, &tx).await;
    });
    rx
}

fn stream_rollback(guard: StackGuard) -> mpsc::Receiver<RunEvent> {
    let (tx, rx) = mpsc::channel(256);
    tokio::spawn(async move {
        let _guard = guard;
        let agent = match sys::agent() {
            Ok(a) => a,
            Err(err) => {
                let _ = tx.send(RunEvent::Error { message: err.to_string() }).await;
                return;
            }
        };
        let mut events = match agent.call(Op::FeatherRollback).await {
            Ok(rx) => rx,
            Err(err) => {
                let _ = tx.send(RunEvent::Error { message: err.to_string() }).await;
                return;
            }
        };
        forward_agent_events(&mut events, &tx).await;
    });
    rx
}

async fn forward_agent_events(events: &mut mpsc::Receiver<Event>, tx: &mpsc::Sender<RunEvent>) {
    while let Some(ev) = events.recv().await {
        match ev {
            Event::Line { stream, text } => {
                let s = if stream == "stderr" { "stderr" } else { "stdout" };
                let _ = tx.send(RunEvent::Line { stream: s, text }).await;
            }
            Event::Exit { code } => {
                let _ = tx.send(RunEvent::Done { code }).await;
                return;
            }
            Event::Error { error } => {
                let _ = tx.send(RunEvent::Error { message: error.message }).await;
                return;
            }
            _ => break,
        }
    }
}

async fn download_archive(
    state: &AppState,
    url: &str,
    expected_sha256: Option<&str>,
    tx: &mpsc::Sender<RunEvent>,
) -> Result<(String, String), String> {
    let resp = state
        .http
        .get(url)
        .header("User-Agent", format!("FeatherOS/{}", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(300))
        .send()
        .await
        .map_err(|e| format!("Download failed: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("Cloud server returned HTTP {}", resp.status().as_u16()));
    }
    let total = resp.content_length();
    if let Some(len) = total
        && len as usize > MAX_UPDATE_ARCHIVE
    {
        return Err("Remote archive exceeds 150 MiB limit".into());
    }

    let dest = incoming_archive_path(state, "cloud").await.map_err(|e| e.to_string())?;
    let mut file = tokio::fs::File::create(&dest)
        .await
        .map_err(|e| format!("Cannot create staging file {}: {e}", dest.display()))?;

    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let mut next_report: u64 = 2 * 1024 * 1024;
    let mut stream = resp.bytes_stream();

    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| {
            let _ = std::fs::remove_file(&dest);
            format!("Download interrupted: {e}")
        })?;
        downloaded += bytes.len() as u64;
        if downloaded as usize > MAX_UPDATE_ARCHIVE {
            let _ = std::fs::remove_file(&dest);
            return Err("Remote archive exceeded 150 MiB limit".into());
        }
        hasher.update(&bytes);
        file.write_all(&bytes).await.map_err(|e| {
            let _ = std::fs::remove_file(&dest);
            format!("Disk write failed: {e}")
        })?;
        if downloaded >= next_report {
            next_report += 4 * 1024 * 1024;
            let mb = downloaded as f64 / (1024.0 * 1024.0);
            let msg = match total {
                Some(t) if t > 0 => format!(
                    "Downloaded {mb:.1} / {:.1} MiB ({:.0}%)",
                    t as f64 / (1024.0 * 1024.0),
                    (downloaded as f64 / t as f64) * 100.0
                ),
                _ => format!("Downloaded {mb:.1} MiB…"),
            };
            let _ = tx.send(RunEvent::Line { stream: "stdout", text: msg }).await;
        }
    }
    file.flush().await.map_err(|e| format!("Flush failed: {e}"))?;
    drop(file);

    let computed = hex::encode(hasher.finalize());
    let _ = tx
        .send(RunEvent::Line {
            stream: "stdout",
            text: format!("Download complete ({:.1} MiB). SHA-256: {computed}", downloaded as f64 / (1024.0 * 1024.0)),
        })
        .await;

    if let Some(expected) = expected_sha256 {
        let exp = expected.trim().to_ascii_lowercase();
        if computed != exp {
            let _ = std::fs::remove_file(&dest);
            return Err(format!("SHA-256 verification failed! Expected {exp}, got {computed}."));
        }
        let _ = tx
            .send(RunEvent::Line { stream: "stdout", text: "Cloud SHA-256 checksum matched.".into() })
            .await;
    }

    Ok((dest.to_string_lossy().to_string(), computed))
}

async fn incoming_archive_path(state: &AppState, prefix: &str) -> ApiResult<PathBuf> {
    let fname = format!("feather-update-{prefix}-{}.tar.gz", now_unix());
    // Prefer `/var/lib/featheros/updates/incoming` when running on Linux under `/var/lib/featheros`
    let preferred = PathBuf::from(INCOMING_DIR);
    if tokio::fs::create_dir_all(&preferred).await.is_ok() {
        return Ok(preferred.join(&fname));
    }
    // Fallback for dev/embedded runs or restricted permissions: `/tmp/feather-update-*.tar.gz`
    let fallback = state.cfg.data_dir.join("updates").join("incoming");
    if cfg!(not(target_os = "linux")) && tokio::fs::create_dir_all(&fallback).await.is_ok() {
        return Ok(fallback.join(&fname));
    }
    Ok(PathBuf::from("/tmp").join(&fname))
}

async fn fetch_text(http: &reqwest::Client, url: &str) -> ApiResult<String> {
    let resp = http
        .get(url)
        .header("User-Agent", format!("FeatherOS/{}", env!("CARGO_PKG_VERSION")))
        .header("Accept", "application/vnd.github+json, application/json, text/plain")
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| AppError::BadRequest(format!("Could not reach update server: {e}")))?;

    if !resp.status().is_success() {
        return Err(AppError::BadRequest(format!(
            "Update server returned HTTP {} for {url}",
            resp.status().as_u16()
        )));
    }
    resp.text()
        .await
        .map_err(|e| AppError::BadRequest(format!("Failed reading update server response: {e}")))
}

async fn load_config(pool: &sqlx::SqlitePool) -> ApiResult<CloudUpdateConfig> {
    let row: Option<(String,)> = sqlx::query_as("SELECT value FROM settings WHERE key = 'cloud_update_config'")
        .fetch_optional(pool)
        .await?;
    Ok(row.and_then(|(s,)| serde_json::from_str(&s).ok()).unwrap_or_default())
}

async fn load_last_check(pool: &sqlx::SqlitePool) -> ApiResult<Option<CloudCheckResult>> {
    let row: Option<(String,)> = sqlx::query_as("SELECT value FROM settings WHERE key = 'cloud_update_last_check'")
        .fetch_optional(pool)
        .await?;
    Ok(row.and_then(|(s,)| serde_json::from_str(&s).ok()))
}

// Keep reference to self_update::validate_archive_path visible for tests
#[allow(dead_code)]
fn _assert_imports() {
    let _ = self_update::BINARIES;
}
