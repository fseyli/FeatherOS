//! Transactional A/B OS update endpoints (RAUC), rollback, Feather Rescue
//! health checks, network reset, and redacted support-bundle export (M4).

use std::net::SocketAddr;

use axum::{
    Json,
    extract::{ConnectInfo, Query, State, WebSocketUpgrade, ws::Message},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use feather_core::{
    protocol::{Event, Op},
    updates::{RaucStatus, RescueHealthReport, validate_bundle_ref},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::stacks::RunEvent;
use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    state::{AppState, StackGuard},
    sys,
};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSettings {
    /// `"stable"` or `"beta"`
    pub channel: String,
    pub auto_updates: bool,
    pub maintenance_window: String,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            channel: "stable".into(),
            auto_updates: true,
            maintenance_window: "04:00".into(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AbUpdatesStatus {
    pub version: String,
    pub settings: UpdateSettings,
    pub rauc: RaucStatus,
    pub last_failure_log: Option<String>,
}

pub async fn get_ab_updates(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<AbUpdatesStatus>> {
    user.require_admin()?;
    let settings = load_update_settings(&state.db).await?;
    let val = sys::agent()?.action(Op::RaucStatus).await?;
    let rauc: RaucStatus = serde_json::from_value(val).map_err(|e| AppError::Internal(e.into()))?;
    let last_failure_log = std::fs::read_to_string("/var/lib/feather-agent/last-boot-failure.log")
        .ok()
        .filter(|s| !s.trim().is_empty());

    Ok(Json(AbUpdatesStatus {
        version: env!("CARGO_PKG_VERSION").into(),
        settings,
        rauc,
        last_failure_log,
    }))
}

pub async fn save_ab_settings(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(body): Json<UpdateSettings>,
) -> ApiResult<Json<UpdateSettings>> {
    user.require_admin()?;
    if !matches!(body.channel.as_str(), "stable" | "beta") {
        return Err(AppError::BadRequest("channel must be `stable` or `beta`".into()));
    }
    let raw = serde_json::to_string(&body).map_err(|e| AppError::Internal(e.into()))?;
    sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES ('ab_update_settings', ?)")
        .bind(&raw)
        .execute(&state.db)
        .await?;
    db::audit(
        &state.db,
        Some(&user.username),
        "system.update_settings",
        Some(&format!("channel={} auto={}", body.channel, body.auto_updates)),
        Some(addr.ip()),
    )
    .await;
    Ok(Json(body))
}

#[derive(Deserialize)]
pub struct BundleQuery {
    bundle: String,
}

/// `GET /api/v1/system/ab-updates/install?bundle=...` (WebSocket → persisted SQLite Job).
pub async fn install_ab_bundle(
    user: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<BundleQuery>,
    upgrade: WebSocketUpgrade,
) -> ApiResult<Response> {
    user.require_admin()?;
    validate_bundle_ref(&q.bundle)?;
    let bundle = q.bundle.trim().to_owned();
    db::audit(&state.db, Some(&user.username), "system.ab_install", Some(&bundle), None).await;

    Ok(upgrade.on_upgrade(move |mut socket| async move {
        let started = match state.lock_stack("__ab_update") {
            Ok(guard) => {
                let events = stream_rauc_install(bundle, guard);
                match state
                    .jobs
                    .start("system.ab_install", "Install A/B OS update bundle", None, Some(&user.username), events)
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

fn stream_rauc_install(bundle: String, guard: StackGuard) -> mpsc::Receiver<RunEvent> {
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
        let _ = tx.send(RunEvent::Line { stream: "info", text: format!("$ rauc install {bundle}") }).await;
        let mut events = match agent.call(Op::RaucInstall { bundle }).await {
            Ok(rx) => rx,
            Err(err) => {
                let _ = tx.send(RunEvent::Error { message: err.to_string() }).await;
                return;
            }
        };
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
    });
    rx
}

pub async fn rollback_slot(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    sys::agent()?
        .action(Op::RaucMark { action: "active".into(), slot: "other".into() })
        .await?;
    db::audit(&state.db, Some(&user.username), "system.ab_rollback_scheduled", None, Some(addr.ip())).await;
    Ok(Json(json!({ "ok": true, "message": "Previous OS slot marked active for next restart." })))
}

pub async fn mark_slot_good(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    sys::agent()?
        .action(Op::RaucMark { action: "good".into(), slot: "booted".into() })
        .await?;
    db::audit(&state.db, Some(&user.username), "system.ab_marked_good", None, Some(addr.ip())).await;
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------------------
// Feather Recovery & Rescue endpoints (Install14Recovery)
// ---------------------------------------------------------------------------

pub async fn rescue_check(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
) -> ApiResult<Json<RescueHealthReport>> {
    user.require_admin()?;
    let val = sys::agent()?.action(Op::RescueHealthCheck { mark_good: false }).await?;
    let report: RescueHealthReport =
        serde_json::from_value(val).map_err(|e| AppError::Internal(e.into()))?;
    db::audit(
        &state.db,
        Some(&user.username),
        "recovery.rescue_check",
        Some(if report.healthy { "healthy" } else { "degraded" }),
        Some(addr.ip()),
    )
    .await;
    Ok(Json(report))
}

pub async fn reset_network(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let val = sys::agent()?.action(Op::RecoveryResetNetwork).await?;
    db::audit(&state.db, Some(&user.username), "recovery.reset_network", None, Some(addr.ip())).await;
    Ok(Json(val))
}

pub async fn export_support_bundle(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
) -> ApiResult<Response> {
    user.require_admin()?;
    let val = sys::agent()?.action(Op::RecoverySupportBundle).await?;
    let text = val
        .get("bundle")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    db::audit(&state.db, Some(&user.username), "recovery.support_bundle_exported", None, Some(addr.ip())).await;
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (header::CONTENT_DISPOSITION, "attachment; filename=\"feather-support-bundle.txt\""),
        ],
        text,
    )
        .into_response())
}

async fn load_update_settings(pool: &sqlx::SqlitePool) -> ApiResult<UpdateSettings> {
    let row: Option<(String,)> = sqlx::query_as("SELECT value FROM settings WHERE key = 'ab_update_settings'")
        .fetch_optional(pool)
        .await?;
    Ok(row
        .and_then(|(s,)| serde_json::from_str(&s).ok())
        .unwrap_or_default())
}
