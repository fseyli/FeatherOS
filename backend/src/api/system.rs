//! Power controls and operating-system updates (apt).

use axum::{
    Json,
    extract::{Query, State, WebSocketUpgrade, ws::Message},
    http::StatusCode,
    response::Response,
};
use feather_core::protocol::{Event, Op, PowerAction};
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

#[derive(Deserialize)]
pub struct Power {
    action: String,
}

/// `POST /api/system/power` — `reboot` or `shutdown`, two seconds after replying.
pub async fn power(user: AuthUser, State(state): State<AppState>, headers: axum::http::HeaderMap, Json(body): Json<Power>) -> ApiResult<StatusCode> {
    user.require_admin()?;
    let what = if body.action == "reboot" { "Restart the server" } else { "Shut down the server" };
    super::approvals::guard(&state, &user, &headers, what).await?;
    let verb = match body.action.as_str() {
        "reboot" => "reboot",
        "shutdown" => "poweroff",
        _ => return Err(AppError::BadRequest("action must be reboot or shutdown".into())),
    };
    let action = if verb == "reboot" { PowerAction::Reboot } else { PowerAction::Poweroff };
    db::audit(&state.db, Some(&user.username), &format!("system.{}", body.action), None, None).await;
    tracing::warn!(action = %body.action, user = %user.username, "power action requested");
    // The agent waits two seconds before acting so this reply reaches the browser.
    sys::agent()?.action(Op::Power { action }).await?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Upgradable {
    name: String,
    from: Option<String>,
    to: String,
    security: bool,
}

pub fn parse_apt_list(text: &str) -> Vec<Upgradable> {
    text.lines()
        .filter(|l| l.contains("[upgradable from:"))
        .filter_map(|line| {
            let (name_suite, rest) = line.split_once(' ')?;
            let (name, suite) = name_suite.split_once('/')?;
            let to = rest.split_whitespace().next()?.to_owned();
            let from = line.split("[upgradable from: ").nth(1).map(|s| s.trim_end_matches(']').trim().to_owned());
            Some(Upgradable { name: name.to_owned(), security: suite.contains("security"), from, to })
        })
        .collect()
}

/// `GET /api/system/updates` — packages with newer versions (from the last refresh).
pub async fn updates(_user: AuthUser) -> ApiResult<Json<Value>> {
    let out = sys::run("apt", ["list", "--upgradable"], None, sys::LONG).await?;
    let packages = parse_apt_list(&out.stdout);
    let last_refresh = std::fs::metadata("/var/lib/apt/lists")
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    let reboot_required = std::path::Path::new("/run/reboot-required").exists();
    Ok(Json(json!({
        "packages": packages,
        "lastRefresh": last_refresh,
        "rebootRequired": reboot_required,
        "version": env!("CARGO_PKG_VERSION"),
    })))
}

#[derive(Deserialize)]
pub struct UpdateQuery {
    /// `refresh` (apt-get update) or `upgrade` (refresh, then upgrade everything).
    action: String,
}

/// `GET /api/system/updates/run?action=` (WebSocket) — streams apt's output.
pub async fn run_updates(
    user: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<UpdateQuery>,
    upgrade: WebSocketUpgrade,
) -> ApiResult<Response> {
    user.require_admin()?;
    let steps: Vec<Vec<&'static str>> = match query.action.as_str() {
        "refresh" => vec![vec!["update"]],
        "upgrade" => vec![
            vec!["update"],
            vec!["-y", "-o", "Dpkg::Options::=--force-confdef", "-o", "Dpkg::Options::=--force-confold", "full-upgrade"],
            vec!["-y", "autoremove"],
        ],
        _ => return Err(AppError::BadRequest("action must be refresh or upgrade".into())),
    };
    db::audit(&state.db, Some(&user.username), &format!("system.update_{}", query.action), None, None).await;
    let title = if query.action == "upgrade" { "Install system updates" } else { "Check for system updates" };
    Ok(upgrade.on_upgrade(move |mut socket| async move {
        let started = match state.lock_stack("__system_update") {
            Ok(guard) => {
                let events = stream_apt(steps, guard);
                match state.jobs.start(&format!("system.{}", query.action), title, None, Some(&user.username), events).await {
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
                let event = RunEvent::Error { message };
                let _ = socket.send(Message::Text(serde_json::to_string(&event).unwrap_or_default().into())).await;
                super::close_gracefully(socket).await;
            }
        }
    }))
}

/// Run the apt steps through the agent, one after another, as [`RunEvent`]s.
fn stream_apt(steps: Vec<Vec<&'static str>>, guard: StackGuard) -> mpsc::Receiver<RunEvent> {
    let (tx, rx) = mpsc::channel(512);
    tokio::spawn(async move {
        let _guard = guard;
        let agent = match sys::agent() {
            Ok(a) => a,
            Err(err) => {
                let _ = tx.send(RunEvent::Error { message: err.to_string() }).await;
                return;
            }
        };
        for args in steps {
            let _ = tx.send(RunEvent::Line { stream: "info", text: format!("$ apt-get {}", args.join(" ")) }).await;
            let op = Op::Stream { program: "apt-get".into(), args: args.iter().map(|a| a.to_string()).collect() };
            let mut events = match agent.call(op).await {
                Ok(rx) => rx,
                Err(err) => {
                    let _ = tx.send(RunEvent::Error { message: err.to_string() }).await;
                    return;
                }
            };
            let mut code = -1;
            while let Some(event) = events.recv().await {
                match event {
                    Event::Line { stream, text } => {
                        let stream = if stream == "stderr" { "stderr" } else { "stdout" };
                        let _ = tx.send(RunEvent::Line { stream, text }).await;
                    }
                    Event::Exit { code: c } => {
                        code = c;
                        break;
                    }
                    Event::Error { error } => {
                        let _ = tx.send(RunEvent::Error { message: error.message }).await;
                        return;
                    }
                    _ => break,
                }
            }
            if code != 0 {
                let _ = tx.send(RunEvent::Done { code }).await;
                return;
            }
        }
        let _ = tx.send(RunEvent::Done { code: 0 }).await;
    });
    rx
}

pub async fn compatibility(user: AuthUser) -> ApiResult<Json<serde_json::Value>> {
    user.require_admin()?;
    let report = tokio::task::spawn_blocking(feather_core::hardware::probe_hardware).await
        .map_err(|e| AppError::Internal(e.into()))?;
    let power = super::pulse::probe_power_quiet().await;
    let smart = ["/usr/sbin/smartctl", "/usr/bin/smartctl"].iter().any(|p| std::path::Path::new(p).is_file());
    Ok(Json(serde_json::json!({"hardware":report,"power":power,"smartAvailable":smart,
        "kvmDevice":std::path::Path::new("/dev/kvm").exists()})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apt_list() {
        let text = "Listing...\nopenssl/stable-security 3.5.1-1+deb13u1 amd64 [upgradable from: 3.5.1-1]\ndocker-ce/trixie 5:28.3.0-1~debian.13~trixie amd64 [upgradable from: 5:28.2.2-1~debian.13~trixie]\n";
        let list = parse_apt_list(text);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "openssl");
        assert!(list[0].security);
        assert_eq!(list[0].to, "3.5.1-1+deb13u1");
        assert_eq!(list[1].from.as_deref(), Some("5:28.2.2-1~debian.13~trixie"));
        assert!(!list[1].security);
    }
}
