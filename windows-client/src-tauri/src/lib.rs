pub mod api;
pub mod backup_watcher;
pub mod config;
pub mod desktop;
pub mod discovery;
pub mod ondemand;
pub mod pcprofile;
pub mod peerdrop;
pub mod smb;

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{
    Emitter, Manager, PhysicalPosition, State, WindowEvent,
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};
use tokio::sync::mpsc;

use crate::{
    api::TelemetrySummary,
    backup_watcher::{BackupWatcherManager, FolderSyncReport},
    config::{ClientConfig, QuickActionConfig, SmbSettings, WatchFolder},
    discovery::{DiscoveredServer, ResolvedEndpoint},
    smb::SmbMountResult,
};

pub struct AppState {
    pub http: reqwest::Client,
    pub cfg: Mutex<ClientConfig>,
    pub active_endpoint: Mutex<Option<ResolvedEndpoint>>,
    pub last_reports: Mutex<Vec<FolderSyncReport>>,
    pub watcher: Arc<BackupWatcherManager>,
    pub dialog_open: AtomicBool,
    /// Files PeerDrop saved on this PC since the app started (newest first).
    pub received: Mutex<Vec<peerdrop::ReceivedFile>>,
    /// Folder syncs in flight; the tray shows the syncing icon while above zero.
    pub syncing: AtomicUsize,
    /// Files from Explorer's "Send with Feather" waiting for the user to pick a device.
    pub pending_send: Mutex<Vec<String>>,
}

static APP_HANDLE: std::sync::OnceLock<tauri::AppHandle> = std::sync::OnceLock::new();

/// Shows a native Windows notification (no-op before the app has started).
fn notify(title: &str, body: &str) {
    use tauri_plugin_notification::NotificationExt;
    if let Some(app) = APP_HANDLE.get() {
        let _ = app.notification().builder().title(title).body(body).show();
    }
}

/// Handles a launch (first or repeated): queue "Send with Feather" files and
/// show the window, unless Windows started us in the background.
fn handle_launch(app: &tauri::AppHandle, args: &[String]) {
    let paths = desktop::send_paths(args);
    if !paths.is_empty() {
        if let Some(state) = app.try_state::<Arc<AppState>>() {
            state.pending_send.lock().unwrap_or_else(|e| e.into_inner()).extend(paths);
        }
        show_main(app, Some("peerdrop"));
        let _ = app.emit("send-request", ());
    } else if !args.iter().any(|a| a == desktop::BACKGROUND_FLAG) {
        show_main(app, None);
    }
}

#[tauri::command]
fn take_pending_send(state: State<'_, Arc<AppState>>) -> Vec<String> {
    std::mem::take(&mut *state.pending_send.lock().unwrap_or_else(|e| e.into_inner()))
}

#[tauri::command]
fn desktop_settings() -> desktop::DesktopSettings {
    desktop::settings()
}

#[tauri::command]
fn set_start_with_windows(on: bool) -> Result<desktop::DesktopSettings, String> {
    desktop::set_start_with_windows(on)?;
    Ok(desktop::settings())
}

#[tauri::command]
fn set_explorer_menu(on: bool) -> Result<desktop::DesktopSettings, String> {
    desktop::set_explorer_menu(on)?;
    Ok(desktop::settings())
}

/// Puts the Windows 11 Mica backdrop behind the window; false where unsupported.
#[tauri::command]
fn apply_window_material(window: tauri::WebviewWindow) -> bool {
    if !desktop::supports_mica() {
        return false;
    }
    use tauri::window::{Effect, EffectsBuilder};
    window.set_effects(EffectsBuilder::new().effect(Effect::Mica).build()).is_ok()
}

/// Light, dark or follow Windows (None) for every Feather window, so the
/// title bar and Mica backdrop match the theme chosen in Settings.
#[tauri::command]
fn set_app_theme(app: tauri::AppHandle, theme: Option<String>) {
    let t = match theme.as_deref() {
        Some("light") => Some(tauri::Theme::Light),
        Some("dark") => Some(tauri::Theme::Dark),
        _ => None,
    };
    for win in app.webview_windows().values() {
        let _ = win.set_theme(t);
    }
}

/// Which tray icon to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrayState {
    Online,
    Offline,
    Syncing,
    Attention,
}

impl TrayState {
    fn icon(self) -> tauri::Result<tauri::image::Image<'static>> {
        tauri::image::Image::from_bytes(match self {
            TrayState::Online => include_bytes!("../icons/tray-online.png"),
            TrayState::Offline => include_bytes!("../icons/tray-offline.png"),
            TrayState::Syncing => include_bytes!("../icons/tray-syncing.png"),
            TrayState::Attention => include_bytes!("../icons/tray-attention.png"),
        })
    }

    fn tooltip(self) -> &'static str {
        match self {
            TrayState::Online => "Feather: connected",
            TrayState::Offline => "Feather: server offline",
            TrayState::Syncing => "Feather: syncing folders",
            TrayState::Attention => "Feather: not signed in",
        }
    }
}

fn current_tray_state(state: &AppState, paired: bool) -> TrayState {
    if !paired {
        return TrayState::Attention;
    }
    if state.syncing.load(Ordering::SeqCst) > 0 {
        return TrayState::Syncing;
    }
    match state.active_endpoint.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        Some(ep) if ep.route_kind != "offline" && !ep.url.is_empty() => TrayState::Online,
        _ => TrayState::Offline,
    }
}

/// Counts a folder sync as in flight until dropped.
struct SyncGuard<'a>(&'a AtomicUsize);
impl<'a> SyncGuard<'a> {
    fn new(n: &'a AtomicUsize) -> Self {
        n.fetch_add(1, Ordering::SeqCst);
        SyncGuard(n)
    }
}
impl Drop for SyncGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientStatePayload {
    pub paired: bool,
    pub config: ClientConfig,
    pub endpoint: Option<ResolvedEndpoint>,
    pub recent_reports: Vec<FolderSyncReport>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveStatusPayload {
    pub endpoint: ResolvedEndpoint,
    pub telemetry: Option<TelemetrySummary>,
    pub trust_overall: Option<String>,
    pub error: Option<String>,
}

fn sanitize_folder_segment(raw: &str) -> String {
    let clean: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .take(48)
        .collect();
    if clean.is_empty() || clean == "." || clean == ".." {
        "Documents".into()
    } else {
        clean
    }
}

#[tauri::command]
fn get_state(state: State<'_, Arc<AppState>>) -> ClientStatePayload {
    let cfg = state.cfg.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let endpoint = state.active_endpoint.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let recent_reports = state.last_reports.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let paired = config::load_device_token().is_some()
        && (cfg.lan_url.is_some() || cfg.vpn_url.is_some());
    ClientStatePayload {
        paired,
        config: cfg,
        endpoint,
        recent_reports,
    }
}

#[tauri::command]
async fn discover_servers() -> Vec<DiscoveredServer> {
    discovery::discover_lan_servers(1200).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn pair_server(
    state: State<'_, Arc<AppState>>,
    server_url: String,
    vpn_url: Option<String>,
    username: String,
    password: String,
    totp_code: Option<String>,
    device_name: Option<String>,
    remember: Option<bool>,
) -> Result<ClientStatePayload, String> {
    let norm = discovery::normalize_server_url(&server_url);
    if norm.is_empty() {
        return Err("Please enter a Feather OS server address.".into());
    }
    let dev_name = device_name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            state
                .cfg
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .device_name
                .clone()
        });

    let paired = api::pair_device(
        &state.http,
        &norm,
        &username,
        &password,
        totp_code.as_deref(),
        &dev_name,
    )
    .await
    .map_err(|e| e.to_string())?;

    config::store_device_token(&paired.token)
        .map_err(|e| format!("Windows Credential Manager error: {e}"))?;

    let ep = discovery::resolve_active_endpoint(&state.http, Some(&norm), vpn_url.as_deref()).await;
    {
        let mut cfg = state.cfg.lock().unwrap_or_else(|e| e.into_inner());
        cfg.lan_url = Some(norm);
        cfg.vpn_url = vpn_url
            .map(|u| discovery::normalize_server_url(&u))
            .filter(|u| !u.is_empty());
        cfg.device_name = paired.device_name;
        cfg.token_prefix = Some(paired.token_prefix);
        cfg.smb.username = username.trim().to_owned();
        cfg.remember = remember.unwrap_or(true);
        let _ = config::save_config(&cfg);
        state.watcher.refresh(&cfg.watch_folders);
    }
    *state.active_endpoint.lock().unwrap_or_else(|e| e.into_inner()) = Some(ep);

    Ok(get_state(state))
}

#[tauri::command]
fn disconnect_server(state: State<'_, Arc<AppState>>) -> ClientStatePayload {
    config::clear_device_token();
    {
        let mut cfg = state.cfg.lock().unwrap_or_else(|e| e.into_inner());
        cfg.token_prefix = None;
        let _ = config::save_config(&cfg);
    }
    *state.active_endpoint.lock().unwrap_or_else(|e| e.into_inner()) = None;
    get_state(state)
}

/// Server address and a 12-hour read-only media link token, so the Photos,
/// Music and Movies pages can load images, audio and video directly.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct MediaSession {
    base_url: String,
    token: String,
    expires_at: i64,
}

pub(crate) async fn media_endpoint(state: &Arc<AppState>) -> Result<(String, String), String> {
    let (lan, vpn) = {
        let cfg = state.cfg.lock().unwrap_or_else(|e| e.into_inner());
        (cfg.lan_url.clone(), cfg.vpn_url.clone())
    };
    let endpoint = discovery::resolve_active_endpoint(&state.http, lan.as_deref(), vpn.as_deref()).await;
    if endpoint.route_kind == "offline" || endpoint.url.is_empty() {
        return Err("The server is not reachable right now".into());
    }
    let token = config::load_device_token().ok_or("This PC is not paired with a server")?;
    Ok((endpoint.url.trim_end_matches('/').to_owned(), token))
}

/// The signed-in account's name and profile picture (as a data URL), for the sidebar.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Account {
    username: String,
    display_name: Option<String>,
    avatar: Option<String>,
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[tauri::command]
async fn account_profile(state: State<'_, Arc<AppState>>) -> Result<Account, String> {
    let (base, token) = media_endpoint(&state).await?;
    let resp = state.http.get(format!("{base}/api/auth/profile")).bearer_auth(&token).timeout(std::time::Duration::from_secs(10)).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("The server answered {}", resp.status()));
    }
    let v: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    let mut avatar = None;
    if v["avatarVersion"].as_i64().unwrap_or(0) > 0 {
        let id = v["id"].as_i64().unwrap_or(0);
        if let Ok(r) = state.http.get(format!("{base}/api/auth/avatar/{id}")).bearer_auth(&token).timeout(std::time::Duration::from_secs(10)).send().await
            && r.status().is_success()
            && let Ok(bytes) = r.bytes().await
        {
            avatar = Some(format!("data:image/jpeg;base64,{}", base64(&bytes)));
        }
    }
    Ok(Account {
        username: v["username"].as_str().unwrap_or_default().to_owned(),
        display_name: v["displayName"].as_str().map(str::to_owned),
        avatar,
    })
}

#[tauri::command]
async fn media_session(state: State<'_, Arc<AppState>>) -> Result<MediaSession, String> {
    let (base, token) = media_endpoint(&state).await?;
    let resp = state.http.post(format!("{base}/api/v1/media/token")).bearer_auth(&token).timeout(std::time::Duration::from_secs(10)).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("The server refused media access ({})", resp.status()));
    }
    let v: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    Ok(MediaSession {
        base_url: base,
        token: v["token"].as_str().unwrap_or_default().to_owned(),
        expires_at: v["expiresAt"].as_i64().unwrap_or(0),
    })
}

/// JSON requests to the media API with this PC's device token. Only paths
/// under /api/v1/media/ are allowed, so the page cannot reach anything else.
#[tauri::command]
async fn media_request(state: State<'_, Arc<AppState>>, method: String, path: String, body: Option<serde_json::Value>) -> Result<serde_json::Value, String> {
    // Media, plus the "phone and PC together" endpoints (clipboard, handoff, lost-device check).
    let allowed = ["/api/v1/media/", "/api/v1/clipboard", "/api/v1/handoff", "/api/v1/device/status", "/api/v1/device/wiped"];
    if !allowed.iter().any(|p| path.starts_with(p)) || path.contains("..") || path.contains('#') {
        return Err("only media requests are allowed".into());
    }
    let (base, token) = media_endpoint(&state).await?;
    let method = match method.as_str() {
        "GET" => reqwest::Method::GET,
        "POST" => reqwest::Method::POST,
        "PUT" => reqwest::Method::PUT,
        "DELETE" => reqwest::Method::DELETE,
        _ => return Err("unsupported method".into()),
    };
    let mut req = state.http.request(method, format!("{base}{path}")).bearer_auth(&token).timeout(std::time::Duration::from_secs(30));
    if let Some(b) = body {
        req = req.json(&b);
    }
    let resp = req.send().await.map_err(|e| e.to_string())?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        let msg = serde_json::from_str::<serde_json::Value>(&text).ok().and_then(|v| v["error"].as_str().map(str::to_owned)).unwrap_or_else(|| status.to_string());
        return Err(msg);
    }
    Ok(if text.is_empty() { serde_json::Value::Null } else { serde_json::from_str(&text).unwrap_or(serde_json::Value::Null) })
}

#[tauri::command]
async fn fetch_live_status(state: State<'_, Arc<AppState>>) -> Result<LiveStatusPayload, String> {
    let (lan, vpn) = {
        let cfg = state.cfg.lock().unwrap_or_else(|e| e.into_inner());
        (cfg.lan_url.clone(), cfg.vpn_url.clone())
    };
    let endpoint = discovery::resolve_active_endpoint(&state.http, lan.as_deref(), vpn.as_deref()).await;
    *state.active_endpoint.lock().unwrap_or_else(|e| e.into_inner()) = Some(endpoint.clone());

    if endpoint.route_kind == "offline" || endpoint.url.is_empty() {
        return Ok(LiveStatusPayload {
            endpoint,
            telemetry: None,
            trust_overall: None,
            error: Some("Server unreachable on LAN or VPN".into()),
        });
    }

    let Some(token) = config::load_device_token() else {
        return Ok(LiveStatusPayload {
            endpoint,
            telemetry: None,
            trust_overall: None,
            error: Some("Device not paired".into()),
        });
    };

    let telemetry = match api::fetch_telemetry(&state.http, &endpoint.url, &token).await {
        Ok(t) => Some(t),
        Err(err) => {
            return Ok(LiveStatusPayload {
                endpoint,
                telemetry: None,
                trust_overall: None,
                error: Some(err.to_string()),
            });
        }
    };

    if let Some(ref t) = telemetry {
        let mut cfg = state.cfg.lock().unwrap_or_else(|e| e.into_inner());
        if cfg.server_name != t.hostname {
            cfg.server_name = t.hostname.clone();
            let _ = config::save_config(&cfg);
        }
    }

    let trust_overall = api::fetch_trust_summary(&state.http, &endpoint.url, &token)
        .await
        .ok()
        .and_then(|v| v["overall"].as_str().map(|s| s.to_owned()));

    Ok(LiveStatusPayload {
        endpoint,
        telemetry,
        trust_overall,
        error: None,
    })
}

#[tauri::command]
fn open_dashboard(state: State<'_, Arc<AppState>>, hash_route: Option<String>) -> Result<(), String> {
    let base = state
        .active_endpoint
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|e| e.url.clone())
        .or_else(|| {
            let cfg = state.cfg.lock().unwrap_or_else(|e| e.into_inner());
            cfg.lan_url.clone().or_else(|| cfg.vpn_url.clone())
        })
        .ok_or_else(|| "No Feather server configured".to_owned())?;

    let target = match hash_route.as_deref() {
        Some(r) if !r.is_empty() => format!("{}/#/{}", base.trim_end_matches('/'), r.trim_start_matches('/')),
        _ => base,
    };
    open::that(&target).map_err(|e| format!("Failed to open browser: {e}"))
}

#[tauri::command]
fn save_smb_settings(
    state: State<'_, Arc<AppState>>,
    drive_letter: String,
    share_name: String,
    username: String,
) -> Result<ClientConfig, String> {
    let letter = smb::normalize_drive_letter(&drive_letter).map_err(|e| e.to_string())?;
    let mut cfg = state.cfg.lock().unwrap_or_else(|e| e.into_inner());
    cfg.smb = SmbSettings {
        drive_letter: letter.to_string(),
        share_name: share_name.trim().to_owned(),
        username: username.trim().to_owned(),
    };
    config::save_config(&cfg).map_err(|e| e.to_string())?;
    Ok(cfg.clone())
}

#[tauri::command]
fn mount_smb(
    state: State<'_, Arc<AppState>>,
    password: Option<String>,
    share_override: Option<String>,
    drive_override: Option<String>,
) -> Result<SmbMountResult, String> {
    let host = state
        .active_endpoint
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|e| e.host.clone())
        .or_else(|| {
            let cfg = state.cfg.lock().unwrap_or_else(|e| e.into_inner());
            cfg.lan_url
                .as_deref()
                .or(cfg.vpn_url.as_deref())
                .map(discovery::extract_host)
        })
        .filter(|h| !h.is_empty())
        .ok_or_else(|| "No Feather server host configured".to_owned())?;

    let smb_cfg = state.cfg.lock().unwrap_or_else(|e| e.into_inner()).smb.clone();
    let drive = drive_override.unwrap_or(smb_cfg.drive_letter);
    let share = share_override.unwrap_or(smb_cfg.share_name);
    smb::mount_and_open(
        &host,
        &drive,
        &share,
        Some(smb_cfg.username.as_str()),
        password.as_deref(),
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn unmount_smb(drive_letter: String) -> Result<String, String> {
    smb::unmount_drive(&drive_letter).map_err(|e| e.to_string())
}

#[tauri::command]
async fn pick_watch_folder(state: State<'_, Arc<AppState>>) -> Result<Option<String>, String> {
    state.dialog_open.store(true, Ordering::SeqCst);
    let picked = tokio::task::spawn_blocking(|| rfd::FileDialog::new().pick_folder())
        .await
        .ok()
        .flatten()
        .map(|p| p.to_string_lossy().to_string());
    state.dialog_open.store(false, Ordering::SeqCst);
    Ok(picked)
}

#[tauri::command]
fn add_watch_folder(
    state: State<'_, Arc<AppState>>,
    local_path: String,
    target_folder: Option<String>,
) -> Result<ClientConfig, String> {
    let p = std::path::Path::new(local_path.trim());
    if !p.is_dir() {
        return Err("Selected path is not an existing directory.".into());
    }
    let default_name = p
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Folder");
    let target = sanitize_folder_segment(target_folder.as_deref().unwrap_or(default_name));
    let id = format!("wf-{}", chrono::Utc::now().timestamp_millis());
    let mut cfg = state.cfg.lock().unwrap_or_else(|e| e.into_inner());
    cfg.watch_folders.push(WatchFolder {
        id,
        local_path: p.to_string_lossy().to_string(),
        target_folder: target,
        enabled: true,
        last_sync_at: None,
        files_synced: 0,
        last_attempt_at: None,
        last_success_at: None,
        last_result: None,
    });
    config::save_config(&cfg).map_err(|e| e.to_string())?;
    state.watcher.refresh(&cfg.watch_folders);
    Ok(cfg.clone())
}

#[tauri::command]
fn remove_watch_folder(state: State<'_, Arc<AppState>>, id: String) -> Result<ClientConfig, String> {
    let mut cfg = state.cfg.lock().unwrap_or_else(|e| e.into_inner());
    cfg.watch_folders.retain(|f| f.id != id);
    config::save_config(&cfg).map_err(|e| e.to_string())?;
    state.watcher.refresh(&cfg.watch_folders);
    Ok(cfg.clone())
}

#[tauri::command]
fn toggle_watch_folder(
    state: State<'_, Arc<AppState>>,
    id: String,
    enabled: bool,
) -> Result<ClientConfig, String> {
    let mut cfg = state.cfg.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(f) = cfg.watch_folders.iter_mut().find(|f| f.id == id) {
        f.enabled = enabled;
    }
    config::save_config(&cfg).map_err(|e| e.to_string())?;
    state.watcher.refresh(&cfg.watch_folders);
    Ok(cfg.clone())
}

async fn run_folder_sync(state: &Arc<AppState>, folder_id: &str) -> Result<FolderSyncReport, String> {
    // Watcher and manual runs must not overwrite each other's completion record.
    static RUN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = RUN.lock().await;
    let (lan, vpn, device_id, folder) = {
        let mut cfg = state.cfg.lock().unwrap_or_else(|e| e.into_inner());
        let f = cfg.watch_folders.iter_mut().find(|f| f.id == folder_id)
            .ok_or_else(|| "Watch folder not found".to_owned())?;
        f.begin_attempt(chrono::Utc::now().timestamp());
        let folder = f.clone();
        config::save_config(&cfg).map_err(|err| err.to_string())?;
        (cfg.lan_url.clone(), cfg.vpn_url.clone(), cfg.device_id.clone(), folder)
    };
    let _busy = SyncGuard::new(&state.syncing);
    let token = config::load_device_token();
    let ep = discovery::resolve_active_endpoint(&state.http, lan.as_deref(), vpn.as_deref()).await;
    let report = match token {
        Some(token) if ep.route_kind != "offline" && !ep.url.is_empty() => {
            backup_watcher::sync_folder_once(&state.http, &ep.url, &token, &device_id, &folder).await
        }
        other => {
            let mut report = FolderSyncReport::new(&folder);
            report.error = Some(if other.is_none() { "Device not paired" } else { "Feather OS server is offline." }.into());
            report.finished_at = chrono::Utc::now().timestamp();
            report
        }
    };
    if let Some(err) = &report.error {
        notify("Backup didn't finish", &format!("{}: {err}", folder.local_path));
    }
    {
        let mut cfg = state.cfg.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(f) = cfg.watch_folders.iter_mut().find(|f| f.id == folder_id) {
            f.finish_attempt(report.clone());
        }
        config::save_config(&cfg).map_err(|err| err.to_string())?;
    }
    {
        let mut logs = state.last_reports.lock().unwrap_or_else(|e| e.into_inner());
        logs.insert(0, report.clone());
        logs.truncate(12);
    }
    Ok(report)
}

#[tauri::command]
async fn sync_folder_now(
    state: State<'_, Arc<AppState>>,
    id: String,
) -> Result<FolderSyncReport, String> {
    run_folder_sync(&state, &id).await
}

#[tauri::command]
async fn sync_all_now(state: State<'_, Arc<AppState>>) -> Result<Vec<FolderSyncReport>, String> {
    let ids: Vec<String> = state
        .cfg
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .watch_folders
        .iter()
        .filter(|f| f.enabled)
        .map(|f| f.id.clone())
        .collect();
    let mut reports = Vec::new();
    for id in ids {
        reports.push(run_folder_sync(&state, &id).await?);
    }
    Ok(reports)
}

#[tauri::command]
fn save_quick_action(
    state: State<'_, Arc<AppState>>,
    action: QuickActionConfig,
) -> Result<ClientConfig, String> {
    let mut cfg = state.cfg.lock().unwrap_or_else(|e| e.into_inner());
    cfg.quick_action = action;
    config::save_config(&cfg).map_err(|e| e.to_string())?;
    Ok(cfg.clone())
}

#[tauri::command]
fn save_vpn_fallback(
    state: State<'_, Arc<AppState>>,
    vpn_url: Option<String>,
) -> Result<ClientConfig, String> {
    let mut cfg = state.cfg.lock().unwrap_or_else(|e| e.into_inner());
    cfg.vpn_url = vpn_url
        .map(|u| discovery::normalize_server_url(&u))
        .filter(|u| !u.is_empty());
    config::save_config(&cfg).map_err(|e| e.to_string())?;
    Ok(cfg.clone())
}

#[tauri::command]
fn run_quick_action(state: State<'_, Arc<AppState>>) -> Result<String, String> {
    let qa = state.cfg.lock().unwrap_or_else(|e| e.into_inner()).quick_action.clone();
    match qa.kind.as_str() {
        "terminal" => {
            open_dashboard(state, Some("terminal".into()))?;
            Ok("Opened Web Terminal".into())
        }
        "files" => {
            open_dashboard(state, Some("files".into()))?;
            Ok("Opened Feather Files".into())
        }
        "wol" => {
            let mac = qa
                .wol_mac
                .as_deref()
                .ok_or_else(|| "Configure a server MAC address for Wake-on-LAN first.".to_owned())?;
            api::send_wol_packet(mac).map_err(|e| e.to_string())?;
            Ok(format!("Sent Wake-on-LAN magic packet to {mac}"))
        }
        "secondary_smb" => {
            let res = mount_smb(state, None, qa.secondary_share, qa.secondary_drive)?;
            Ok(res.message)
        }
        _ => {
            open_dashboard(state, None)?;
            Ok("Opened Dashboard".into())
        }
    }
}

/// The URL of the server this PC is using right now (LAN first, then the remote address).
fn current_base(state: &AppState) -> Option<String> {
    state
        .active_endpoint
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .filter(|e| e.route_kind != "offline" && !e.url.is_empty())
        .map(|e| e.url.clone())
        .or_else(|| {
            let cfg = state.cfg.lock().unwrap_or_else(|e| e.into_inner());
            cfg.lan_url.clone().or_else(|| cfg.vpn_url.clone())
        })
}

fn base_and_token(state: &AppState) -> Result<(String, String), String> {
    let base = current_base(state).ok_or_else(|| "Not connected to a Feather server".to_owned())?;
    let token = config::load_device_token().ok_or_else(|| "This PC is not paired yet".to_owned())?;
    Ok((base, token))
}

#[tauri::command]
async fn peerdrop_devices(state: State<'_, Arc<AppState>>) -> Result<Vec<peerdrop::PeerDevice>, String> {
    let (base, token) = base_and_token(&state)?;
    peerdrop::devices(&state.http, &base, &token).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn peerdrop_send(state: State<'_, Arc<AppState>>, paths: Vec<String>, to: String) -> Result<u32, String> {
    let (base, token) = base_and_token(&state)?;
    let mut sent = 0;
    for p in &paths {
        peerdrop::send_file(&state.http, &base, &token, std::path::Path::new(p), &to)
            .await
            .map_err(|e| e.to_string())?;
        sent += 1;
    }
    Ok(sent)
}

#[tauri::command]
async fn peerdrop_pick_and_send(state: State<'_, Arc<AppState>>, to: String) -> Result<u32, String> {
    state.dialog_open.store(true, Ordering::SeqCst);
    let picked = tokio::task::spawn_blocking(|| rfd::FileDialog::new().set_title("Choose files to send").pick_files())
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
    state.dialog_open.store(false, Ordering::SeqCst);
    if picked.is_empty() {
        return Ok(0);
    }
    let (base, token) = base_and_token(&state)?;
    let mut sent = 0;
    for p in &picked {
        peerdrop::send_file(&state.http, &base, &token, p, &to).await.map_err(|e| e.to_string())?;
        sent += 1;
    }
    Ok(sent)
}

async fn receive_and_record(state: &Arc<AppState>, app: Option<&tauri::AppHandle>) -> Result<Vec<peerdrop::ReceivedFile>, String> {
    let (base, token) = base_and_token(state)?;
    let got = peerdrop::receive_pending(&state.http, &base, &token).await.map_err(|e| e.to_string())?;
    if !got.is_empty() {
        let mut list = state.received.lock().unwrap_or_else(|e| e.into_inner());
        for r in got.iter().rev() {
            list.insert(0, r.clone());
        }
        list.truncate(50);
        if let Some(app) = app {
            let _ = app.emit("peerdrop-received", &got);
        }
        let body = match got.as_slice() {
            [one] => format!("{} from {}", one.file_name, one.from_name),
            many => format!("{} files, saved in Downloads/Feather PeerDrop", many.len()),
        };
        notify("PeerDrop", &body);
    }
    Ok(got)
}

#[tauri::command]
async fn peerdrop_receive_now(app: tauri::AppHandle, state: State<'_, Arc<AppState>>) -> Result<Vec<peerdrop::ReceivedFile>, String> {
    let shared = state.inner().clone();
    receive_and_record(&shared, Some(&app)).await
}

#[tauri::command]
async fn peerdrop_recent(state: State<'_, Arc<AppState>>) -> Result<serde_json::Value, String> {
    let received = state.received.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let transfers = match base_and_token(&state) {
        Ok((base, token)) => peerdrop::recent(&state.http, &base, &token).await.unwrap_or_default(),
        Err(_) => vec![],
    };
    Ok(serde_json::json!({ "received": received, "transfers": transfers, "folder": peerdrop::receive_dir().display().to_string() }))
}

#[tauri::command]
fn open_peerdrop_folder() -> Result<(), String> {
    let dir = peerdrop::receive_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    open::that(dir).map_err(|e| e.to_string())
}

/// Installed apps on the server (`GET /api/v1/stacks`), for the Apps page.
#[tauri::command]
async fn list_server_apps(state: State<'_, Arc<AppState>>) -> Result<serde_json::Value, String> {
    let (base, token) = base_and_token(&state)?;
    let resp = state
        .http
        .get(format!("{}/api/v1/stacks", base.trim_end_matches('/')))
        .bearer_auth(&token)
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("apps: HTTP {}", resp.status()));
    }
    let mut v: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    // Absolute icon URLs so the window can show them.
    if let Some(arr) = v.as_array_mut() {
        for app in arr {
            if let Some(icon) = app["app"]["icon"].as_str().filter(|i| i.starts_with('/')) {
                app["app"]["icon"] = serde_json::Value::String(format!("{}{}", base.trim_end_matches('/'), icon));
            }
        }
    }
    Ok(v)
}

/// Open (or focus) the full Feather window, optionally on a page.
#[tauri::command]
fn open_main_window(app: tauri::AppHandle, view: Option<String>) -> Result<(), String> {
    show_main(&app, view.as_deref());
    if let Some(pop) = app.get_webview_window("popover") {
        let _ = pop.hide();
    }
    Ok(())
}

fn show_main(app: &tauri::AppHandle, view: Option<&str>) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        if let Some(v) = view {
            let _ = win.emit("navigate", v);
        }
    }
}

#[tauri::command]
fn wake_server(state: State<'_, Arc<AppState>>) -> Result<String, String> {
    let mac = state
        .cfg
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .quick_action
        .wol_mac
        .clone()
        .filter(|m| !m.trim().is_empty())
        .ok_or_else(|| "Add the server's MAC address in Settings to use Wake-on-LAN".to_owned())?;
    api::send_wol_packet(&mac).map_err(|e| e.to_string())?;
    Ok(format!("Wake-on-LAN packet sent to {mac}"))
}

#[tauri::command]
fn hide_popover(app: tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("popover") {
        let _ = win.hide();
    }
}

#[tauri::command]
fn quit_app(app: tauri::AppHandle) {
    app.exit(0);
}

/// The tray popup tells us how tall its content is, so the window hugs the
/// card (no empty band). Keeps the edge next to the taskbar where it is.
#[tauri::command]
fn fit_popover(app: tauri::AppHandle, height: f64) {
    let Some(win) = app.get_webview_window("popover") else { return };
    let height = height.clamp(200.0, 900.0);
    let (Ok(pos), Ok(old), Ok(scale)) = (win.outer_position(), win.outer_size(), win.scale_factor()) else { return };
    let new_h = (height * scale).round() as i32;
    if (new_h - old.height as i32).abs() < 2 {
        return;
    }
    let near_top = win
        .current_monitor()
        .ok()
        .flatten()
        .is_some_and(|m| pos.y < m.work_area().position.y + m.work_area().size.height as i32 / 2);
    let _ = win.set_size(tauri::LogicalSize::new(380.0, height));
    if !near_top {
        let _ = win.set_position(PhysicalPosition::new(pos.x, pos.y + old.height as i32 - new_h));
    }
}

fn position_popover_above_tray(win: &tauri::WebviewWindow, click_x: f64, click_y: f64) {
    let Ok(win_size) = win.outer_size() else { return };
    let w = win_size.width as i32;
    let h = win_size.height as i32;
    // Like Windows' own flyouts: in the corner of the screen next to the
    // taskbar, inside the work area (so never under the taskbar), with the
    // same gap at any display scaling. The page already has a 10 px clear
    // border around the card, so the window itself only needs 2 px more.
    let mon = win.monitor_from_point(click_x, click_y).ok().flatten().or_else(|| win.current_monitor().ok().flatten());
    let Some(mon) = mon else {
        let _ = win.set_position(PhysicalPosition::new((click_x as i32) - w / 2, (click_y as i32) - h));
        return;
    };
    let gap = (2.0 * mon.scale_factor()).round() as i32;
    let full_pos = mon.position();
    let full = mon.size();
    let work = mon.work_area();
    let (wx, wy) = (work.position.x, work.position.y);
    let (ww, wh) = (work.size.width as i32, work.size.height as i32);
    // Which side the taskbar is on: the side where the work area is smaller than the screen.
    let top = wy > full_pos.y;
    let left = wx > full_pos.x;
    let right = !left && wx + ww < full_pos.x + full.width as i32;
    let x = if left { wx + gap } else { wx + ww - w - gap };
    let y = if top { wy + gap } else { wy + wh - h - gap };
    // A taskbar on the left or right: line the popup up with the click instead.
    let y = if left || right { ((click_y as i32) - h / 2).clamp(wy + gap, (wy + wh - h - gap).max(wy + gap)) } else { y };
    let _ = win.set_position(PhysicalPosition::new(x.max(wx), y.max(wy)));
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let (watch_tx, mut watch_rx) = mpsc::unbounded_channel::<String>();
    let watcher = BackupWatcherManager::new(watch_tx);
    let initial_cfg = config::load_config();
    watcher.refresh(&initial_cfg.watch_folders);

    let http = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .user_agent(concat!("FeatherWindowsClient/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("build reqwest client");

    let shared = Arc::new(AppState {
        http,
        cfg: Mutex::new(initial_cfg),
        active_endpoint: Mutex::new(None),
        last_reports: Mutex::new(Vec::new()),
        watcher,
        dialog_open: AtomicBool::new(false),
        received: Mutex::new(Vec::new()),
        syncing: AtomicUsize::new(0),
        pending_send: Mutex::new(Vec::new()),
    });

    let bg_state = shared.clone();

    tauri::Builder::default()
        // Must be the first plugin: a second launch (e.g. from Explorer's menu) hands its arguments to this one.
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| handle_launch(app, &argv)))
        .plugin(tauri_plugin_notification::init())
        .manage(shared.clone())
        .setup(move |app| {
            let _ = APP_HANDLE.set(app.handle().clone());
            // Files on demand: reconnect the Feather folder if it was turned on.
            ondemand::spawn(shared.clone());
            // Spawn debounced filesystem backup watcher loop
            tauri::async_runtime::spawn(async move {
                let mut pending = std::collections::HashSet::<String>::new();
                loop {
                    tokio::select! {
                        Some(fid) = watch_rx.recv() => {
                            pending.insert(fid);
                        }
                        _ = tokio::time::sleep(Duration::from_secs(3)), if !pending.is_empty() => {
                            let batch: Vec<String> = pending.drain().collect();
                            for fid in batch {
                                let _ = run_folder_sync(&bg_state, &fid).await;
                            }
                        }
                    }
                }
            });

            // Receive PeerDrop files sent to this PC (every 20 s while paired).
            let pd_state = shared.clone();
            let pd_app = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(20)).await;
                    if config::load_device_token().is_some() {
                        let _ = receive_and_record(&pd_state, Some(&pd_app)).await;
                    }
                }
            });

            // Closing the main window hides it; Feather keeps running in the tray.
            if let Some(main) = app.get_webview_window("main") {
                let handle = main.clone();
                main.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = handle.hide();
                    }
                });
                // First run (not paired yet): open the sign-in window straight away.
                if config::load_device_token().is_none() {
                    let _ = main.show();
                }
            }
            // Files passed by Explorer's "Send with Feather" on a cold start.
            let args: Vec<String> = std::env::args().collect();
            if !desktop::send_paths(&args).is_empty() {
                handle_launch(app.handle(), &args);
            }

            // Build system tray icon & context menu
            let open_item = MenuItem::with_id(app, "open", "Open Feather", true, None::<&str>)?;
            let dash_item = MenuItem::with_id(app, "dashboard", "Go to Dashboard", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit Feather Client", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open_item, &dash_item, &quit_item])?;

            let tray_state = shared.clone();
            let mut tray_builder = TrayIconBuilder::with_id("feather-tray")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(move |app, event| match event.id().as_ref() {
                    "open" => show_main(app, None),
                    "dashboard" => {
                        let url = tray_state
                            .active_endpoint
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .as_ref()
                            .map(|e| e.url.clone())
                            .or_else(|| {
                                let c = tray_state.cfg.lock().unwrap_or_else(|e| e.into_inner());
                                c.lan_url.clone().or_else(|| c.vpn_url.clone())
                            });
                        if let Some(u) = url {
                            let _ = open::that(u);
                        }
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        position,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        if let Some(win) = app.get_webview_window("popover") {
                            if win.is_visible().unwrap_or(false) {
                                let _ = win.hide();
                            } else {
                                position_popover_above_tray(&win, position.x, position.y);
                                let _ = win.show();
                                let _ = win.set_focus();
                            }
                        }
                    }
                });

            let first = current_tray_state(&shared, config::load_device_token().is_some());
            tray_builder = tray_builder.icon(first.icon()?).tooltip(first.tooltip());
            let tray = tray_builder.build(app)?;

            // Keep the tray icon in step with the connection: re-probe the server
            // every 30 s, check for running syncs every 3 s.
            let tray_app_state = shared.clone();
            tauri::async_runtime::spawn(async move {
                let mut shown = first;
                let mut tick: u32 = 0;
                loop {
                    let paired = config::load_device_token().is_some();
                    if paired && tick.is_multiple_of(10) {
                        let (lan, vpn) = {
                            let cfg = tray_app_state.cfg.lock().unwrap_or_else(|e| e.into_inner());
                            (cfg.lan_url.clone(), cfg.vpn_url.clone())
                        };
                        let ep = discovery::resolve_active_endpoint(&tray_app_state.http, lan.as_deref(), vpn.as_deref()).await;
                        *tray_app_state.active_endpoint.lock().unwrap_or_else(|e| e.into_inner()) = Some(ep);
                    }
                    let next = current_tray_state(&tray_app_state, paired);
                    if next != shown
                        && let Ok(icon) = next.icon()
                    {
                        let _ = tray.set_icon(Some(icon));
                        let _ = tray.set_tooltip(Some(next.tooltip()));
                        shown = next;
                    }
                    tick = tick.wrapping_add(1);
                    tokio::time::sleep(Duration::from_secs(3)).await;
                }
            });

            // Auto-hide popover when focus is lost (unless a native folder picker dialog is active)
            if let Some(win) = app.get_webview_window("popover") {
                let blur_state = shared.clone();
                let win_handle = win.clone();
                win.on_window_event(move |event| {
                    if let WindowEvent::Focused(false) = event
                        && !blur_state.dialog_open.load(Ordering::SeqCst)
                    {
                        let _ = win_handle.hide();
                    }
                });
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            fit_popover,
            pcprofile::pc_profile_save,
            ondemand::ondemand_status,
            ondemand::ondemand_set,
            ondemand::ondemand_open,
            pcprofile::pc_profile_list,
            pcprofile::pc_profile_restore,
            set_app_theme,
            get_state,
            discover_servers,
            pair_server,
            disconnect_server,
            fetch_live_status,
            open_dashboard,
            save_smb_settings,
            mount_smb,
            unmount_smb,
            pick_watch_folder,
            add_watch_folder,
            remove_watch_folder,
            toggle_watch_folder,
            sync_folder_now,
            sync_all_now,
            save_quick_action,
            save_vpn_fallback,
            run_quick_action,
            hide_popover,
            quit_app,
            peerdrop_devices,
            peerdrop_send,
            peerdrop_pick_and_send,
            peerdrop_receive_now,
            peerdrop_recent,
            open_peerdrop_folder,
            list_server_apps,
            open_main_window,
            wake_server,
            take_pending_send,
            desktop_settings,
            set_start_with_windows,
            set_explorer_menu,
            apply_window_material,
            media_session,
            media_request,
            account_profile,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Feather Client")
        .run(|app, event| {
            // "Remember me" was off: sign this PC out when Feather quits.
            if let tauri::RunEvent::Exit = event {
                let state = app.state::<Arc<AppState>>();
                let mut cfg = state.cfg.lock().unwrap_or_else(|e| e.into_inner());
                if !cfg.remember && cfg.token_prefix.is_some() {
                    config::clear_device_token();
                    cfg.token_prefix = None;
                    let _ = config::save_config(&cfg);
                }
            }
        });
}
