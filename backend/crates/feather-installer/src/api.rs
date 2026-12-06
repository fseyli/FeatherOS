//! Authenticated HTTP + WebSocket API for `feather-installer`.

use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use axum::{
    Json, Router,
    extract::{
        ConnectInfo, Path, Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use feather_core::{CoreError, ErrorKind, power};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    disks,
    executor::{InstallEvent, InstallRunner},
    hardware, network_check,
    pairing::{PAIRING_COOKIE, PairingManager, encode_qr},
    plan::InstallPlan,
};

pub struct InstallerState {
    pub pairing: PairingManager,
    pub runner: Arc<InstallRunner>,
    pub draft_plan: Mutex<InstallPlan>,
    pub state_dir: PathBuf,
    pub lan_url: String,
    pub require_pairing_local: bool,
    pub image_verified: bool,
    pub unattended_found: Option<String>,
}

impl InstallerState {
    pub fn is_authorized(&self, addr: SocketAddr, jar: &CookieJar) -> bool {
        if !self.require_pairing_local && addr.ip().is_loopback() {
            return true;
        }
        jar.get(PAIRING_COOKIE)
            .is_some_and(|c| self.pairing.validate_session(c.value()))
    }

    pub fn save_draft(&self, plan: &InstallPlan) {
        let _ = std::fs::create_dir_all(&self.state_dir);
        let mut to_save = plan.clone();
        // Never persist plaintext admin password to disk in draft state.
        to_save.account.password = None;
        if let Ok(json) = serde_json::to_string_pretty(&to_save) {
            let _ = std::fs::write(self.state_dir.join("draft-plan.json"), json);
        }
    }
}

pub fn router(state: Arc<InstallerState>) -> Router {
    Router::new()
        .route("/api/installer/status", get(status))
        .route("/api/installer/pair", post(pair))
        .route("/api/installer/qr.svg", get(qr_svg))
        .route("/api/installer/hardware", get(get_hardware))
        .route("/api/installer/disks", get(get_disks))
        .route("/api/installer/disks/{name}/blink", post(blink_disk))
        .route("/api/installer/network/check", get(check_network))
        .route("/api/installer/power/auto-on", post(enable_auto_power_on))
        .route("/api/installer/plan", get(get_plan).put(put_plan))
        .route("/api/installer/plan/validate", post(validate_plan))
        .route("/api/installer/plan/export", post(export_plan))
        .route("/api/installer/plan/import", post(import_plan))
        .route("/api/installer/execute", post(execute_install))
        .route("/api/installer/cancel", post(cancel_install))
        .route("/api/installer/progress", get(get_progress))
        .route("/api/installer/progress/ws", get(progress_ws))
        .route("/api/installer/recovery-key", get(get_recovery_key))
        .route("/api/installer/recovery-key/confirm", post(confirm_recovery_key))
        .route("/api/installer/reboot", post(reboot_host))
        .fallback(crate::assets::serve)
        .with_state(state)
}

fn core_err(err: CoreError) -> Response {
    let status = match err.kind {
        ErrorKind::BadRequest | ErrorKind::NotFound => StatusCode::BAD_REQUEST,
        ErrorKind::Forbidden => StatusCode::FORBIDDEN,
        ErrorKind::Conflict => StatusCode::CONFLICT,
        ErrorKind::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        ErrorKind::Internal => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(json!({ "error": err.message }))).into_response()
}

fn require_auth(state: &InstallerState, addr: SocketAddr, jar: &CookieJar) -> Result<(), Box<Response>> {
    if state.is_authorized(addr, jar) {
        Ok(())
    } else {
        Err(Box::new(
            (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "Pairing required. Enter the 6-digit code shown on the server screen." })),
            )
                .into_response(),
        ))
    }
}

async fn status(
    State(state): State<Arc<InstallerState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    jar: CookieJar,
) -> Json<Value> {
    let local = addr.ip().is_loopback();
    let authorized = state.is_authorized(addr, &jar);
    let pairing = if local || authorized {
        Some(state.pairing.info())
    } else {
        None
    };
    let snap = state.runner.snapshot();
    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "local": local,
        "paired": authorized,
        "pairingRequired": !authorized,
        "lanUrl": state.lan_url,
        "imageVerified": state.image_verified,
        "unattendedFound": state.unattended_found,
        "installStatus": snap.status,
        "pairing": pairing,
    }))
}

#[derive(Deserialize)]
struct PairRequest {
    code: String,
}

async fn pair(
    State(state): State<Arc<InstallerState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    jar: CookieJar,
    Json(req): Json<PairRequest>,
) -> Response {
    match state.pairing.verify(addr.ip(), &req.code) {
        Ok(token) => {
            let cookie = Cookie::build((PAIRING_COOKIE, token))
                .http_only(true)
                .same_site(SameSite::Strict)
                .path("/")
                .build();
            (jar.add(cookie), Json(json!({ "paired": true }))).into_response()
        }
        Err((msg, lockout_secs)) => (
            if lockout_secs.is_some() { StatusCode::TOO_MANY_REQUESTS } else { StatusCode::UNAUTHORIZED },
            Json(json!({ "error": msg, "lockoutSecs": lockout_secs })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct QrQuery {
    target: Option<String>,
}

async fn qr_svg(
    State(state): State<Arc<InstallerState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    jar: CookieJar,
    Query(q): Query<QrQuery>,
) -> Response {
    if let Err(r) = require_auth(&state, addr, &jar) {
        return *r;
    }
    let payload = match q.target.as_deref() {
        Some(url) if url.starts_with("http://") || url.starts_with("https://") => url.to_owned(),
        _ => {
            let info = state.pairing.info();
            format!("{}/?code={}", state.lan_url.trim_end_matches('/'), info.code)
        }
    };
    match encode_qr(&payload) {
        Some(qr) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "image/svg+xml"), (header::CACHE_CONTROL, "no-store")],
            qr.to_svg(),
        )
            .into_response(),
        None => (StatusCode::BAD_REQUEST, "QR payload too long").into_response(),
    }
}

async fn get_hardware(
    State(state): State<Arc<InstallerState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    jar: CookieJar,
) -> Response {
    if let Err(r) = require_auth(&state, addr, &jar) {
        return *r;
    }
    let hw = tokio::task::spawn_blocking(hardware::probe_hardware).await.unwrap();
    Json(hw).into_response()
}

async fn get_disks(
    State(state): State<Arc<InstallerState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    jar: CookieJar,
) -> Response {
    if let Err(r) = require_auth(&state, addr, &jar) {
        return *r;
    }
    Json(disks::scan_disks().await).into_response()
}

async fn blink_disk(
    State(state): State<Arc<InstallerState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    jar: CookieJar,
    Path(name): Path<String>,
) -> Response {
    if let Err(r) = require_auth(&state, addr, &jar) {
        return *r;
    }
    let dev = format!("/dev/{name}");
    match disks::blink_disk(&dev).await {
        Ok(message) => Json(json!({ "ok": true, "message": message })).into_response(),
        Err(err) => core_err(err),
    }
}

async fn check_network(
    State(state): State<Arc<InstallerState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    jar: CookieJar,
) -> Response {
    if let Err(r) = require_auth(&state, addr, &jar) {
        return *r;
    }
    Json(network_check::run_checks().await).into_response()
}

#[derive(Deserialize)]
struct AutoOnReq {
    enable: bool,
}

async fn enable_auto_power_on(
    State(state): State<Arc<InstallerState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    jar: CookieJar,
    Json(req): Json<AutoOnReq>,
) -> Response {
    if let Err(r) = require_auth(&state, addr, &jar) {
        return *r;
    }
    match power::set_firmware_auto_power_on(req.enable) {
        Ok(verified) => Json(json!({ "verified": verified })).into_response(),
        Err(err) => core_err(err),
    }
}

async fn get_plan(
    State(state): State<Arc<InstallerState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    jar: CookieJar,
) -> Response {
    if let Err(r) = require_auth(&state, addr, &jar) {
        return *r;
    }
    let plan = state.draft_plan.lock().unwrap().clone();
    Json(plan).into_response()
}

async fn put_plan(
    State(state): State<Arc<InstallerState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    jar: CookieJar,
    Json(plan): Json<InstallPlan>,
) -> Response {
    if let Err(r) = require_auth(&state, addr, &jar) {
        return *r;
    }
    state.save_draft(&plan);
    let validation = plan.validate();
    *state.draft_plan.lock().unwrap() = plan;
    Json(validation).into_response()
}

async fn validate_plan(
    State(state): State<Arc<InstallerState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    jar: CookieJar,
    Json(plan): Json<InstallPlan>,
) -> Response {
    if let Err(r) = require_auth(&state, addr, &jar) {
        return *r;
    }
    Json(plan.validate()).into_response()
}

async fn export_plan(
    State(state): State<Arc<InstallerState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    jar: CookieJar,
    Json(plan): Json<InstallPlan>,
) -> Response {
    if let Err(r) = require_auth(&state, addr, &jar) {
        return *r;
    }
    match plan.to_setup_toml() {
        Ok(toml_text) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/toml; charset=utf-8"),
                (header::CONTENT_DISPOSITION, "attachment; filename=\"feather-setup.toml\""),
            ],
            toml_text,
        )
            .into_response(),
        Err(err) => core_err(err),
    }
}

#[derive(Deserialize)]
struct ImportPlanReq {
    toml: String,
}

async fn import_plan(
    State(state): State<Arc<InstallerState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    jar: CookieJar,
    Json(req): Json<ImportPlanReq>,
) -> Response {
    if let Err(r) = require_auth(&state, addr, &jar) {
        return *r;
    }
    match InstallPlan::from_setup_toml(&req.toml) {
        Ok(plan) => {
            state.save_draft(&plan);
            let validation = plan.validate();
            *state.draft_plan.lock().unwrap() = plan.clone();
            Json(json!({ "plan": plan, "validation": validation })).into_response()
        }
        Err(err) => core_err(err),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExecuteReq {
    plan: InstallPlan,
    confirm_serial_last4: String,
}

async fn execute_install(
    State(state): State<Arc<InstallerState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    jar: CookieJar,
    Json(req): Json<ExecuteReq>,
) -> Response {
    if let Err(r) = require_auth(&state, addr, &jar) {
        return *r;
    }
    state.save_draft(&req.plan);
    *state.draft_plan.lock().unwrap() = req.plan.clone();
    match state.runner.start(req.plan, &req.confirm_serial_last4) {
        Ok(()) => Json(json!({ "started": true })).into_response(),
        Err(err) => core_err(err),
    }
}

async fn cancel_install(
    State(state): State<Arc<InstallerState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    jar: CookieJar,
) -> Response {
    if let Err(r) = require_auth(&state, addr, &jar) {
        return *r;
    }
    state.runner.cancel();
    Json(json!({ "cancelling": true })).into_response()
}

async fn get_progress(
    State(state): State<Arc<InstallerState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    jar: CookieJar,
) -> Response {
    if let Err(r) = require_auth(&state, addr, &jar) {
        return *r;
    }
    Json(state.runner.snapshot()).into_response()
}

async fn progress_ws(
    State(state): State<Arc<InstallerState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    jar: CookieJar,
    ws: WebSocketUpgrade,
) -> Response {
    if let Err(r) = require_auth(&state, addr, &jar) {
        return *r;
    }
    ws.on_upgrade(move |socket| stream_progress(socket, state))
}

async fn stream_progress(socket: WebSocket, state: Arc<InstallerState>) {
    let (mut sink, _stream) = socket.split();
    let initial = InstallEvent::Snapshot {
        snapshot: Box::new(state.runner.snapshot()),
    };
    if let Ok(text) = serde_json::to_string(&initial)
        && sink.send(Message::Text(text.into())).await.is_err()
    {
        return;
    }
    let mut rx = state.runner.subscribe();
    while let Ok(ev) = rx.recv().await {
        let is_done = matches!(ev, InstallEvent::Done { .. });
        if let Ok(text) = serde_json::to_string(&ev)
            && sink.send(Message::Text(text.into())).await.is_err()
        {
            break;
        }
        if is_done {
            break;
        }
    }
    let _ = sink.close().await;
}

async fn get_recovery_key(
    State(state): State<Arc<InstallerState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    jar: CookieJar,
) -> Response {
    if let Err(r) = require_auth(&state, addr, &jar) {
        return *r;
    }
    match state.runner.recovery_key() {
        Some(key) => Json(json!({ "recoveryKey": key })).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "No unconfirmed recovery key is held in memory." })),
        )
            .into_response(),
    }
}

async fn confirm_recovery_key(
    State(state): State<Arc<InstallerState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    jar: CookieJar,
) -> Response {
    if let Err(r) = require_auth(&state, addr, &jar) {
        return *r;
    }
    state.runner.confirm_recovery_key();
    Json(json!({ "confirmed": true })).into_response()
}

#[derive(Deserialize, Serialize)]
struct RebootReq {
    action: String, // "reboot" | "poweroff"
}

async fn reboot_host(
    State(state): State<Arc<InstallerState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    jar: CookieJar,
    Json(req): Json<RebootReq>,
) -> Response {
    if let Err(r) = require_auth(&state, addr, &jar) {
        return *r;
    }
    if cfg!(not(target_os = "linux")) {
        return core_err(CoreError::unavailable("reboot/poweroff is only available on Linux"));
    }
    let verb = match req.action.as_str() {
        "reboot" => "reboot",
        "poweroff" => "poweroff",
        _ => return core_err(CoreError::bad("action must be `reboot` or `poweroff`")),
    };
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let _ = feather_core::exec::run("systemctl", &[verb.into()], None, std::time::Duration::from_secs(10)).await;
    });
    Json(json!({ "ok": true, "action": verb })).into_response()
}
