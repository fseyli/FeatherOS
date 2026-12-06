//! Browser terminal: a host shell (or a shell inside a container) on a real
//! pseudo-terminal, bridged to xterm.js over a WebSocket.
//!
//! The host shell is root's, so it is opened by the Feather agent; container
//! shells use the Docker CLI and run here.
//!
//! Client → server: `{"type":"input","data":"…"}` and
//! `{"type":"resize","cols":120,"rows":32}` (text frames).
//! Server → client: terminal output as binary frames, then
//! `{"type":"exit","code":0}` when the shell ends.

use axum::{
    extract::{
        Query, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    response::Response,
};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use feather_core::{
    protocol::{Event, TermIn},
    pty,
};
use portable_pty::CommandBuilder;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::mpsc;

use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    state::AppState,
    sys,
};

#[derive(Deserialize)]
pub struct TerminalQuery {
    #[serde(default = "default_cols")]
    cols: u16,
    #[serde(default = "default_rows")]
    rows: u16,
    /// Open a shell inside this container instead of on the host.
    container: Option<String>,
}

fn default_cols() -> u16 {
    120
}

fn default_rows() -> u16 {
    32
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum ClientMessage {
    Input { data: String },
    Resize { cols: u16, rows: u16 },
}

fn container_shell(id: &str) -> CommandBuilder {
    let mut c = CommandBuilder::new("docker");
    c.args(["exec", "-it", id, "sh", "-c", "if command -v bash >/dev/null 2>&1; then exec bash; else exec sh; fi"]);
    c.env("TERM", "xterm-256color");
    c
}

/// `GET /api/terminal?cols=&rows=&container=` (WebSocket). Administrators only.
pub async fn ws(
    user: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<TerminalQuery>,
    upgrade: WebSocketUpgrade,
) -> ApiResult<Response> {
    user.require_admin()?;
    if let Some(id) = &query.container {
        let ok = !id.is_empty() && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
        if !ok {
            return Err(AppError::BadRequest("invalid container".into()));
        }
    }
    db::audit(&state.db, Some(&user.username), "terminal.open", Some(query.container.as_deref().unwrap_or("host")), None).await;
    Ok(upgrade.on_upgrade(move |socket| session(socket, query)))
}

async fn open(query: &TerminalQuery) -> Result<(mpsc::Sender<TermIn>, mpsc::Receiver<Event>), String> {
    match &query.container {
        Some(id) => {
            let (in_tx, in_rx) = mpsc::channel(64);
            let (out_tx, out_rx) = mpsc::channel(256);
            let command = container_shell(id);
            let (cols, rows) = (query.cols, query.rows);
            tokio::spawn(async move {
                if let Err(error) = pty::session(command, cols, rows, in_rx, out_tx.clone()).await {
                    let _ = out_tx.send(Event::Error { error }).await;
                }
            });
            Ok((in_tx, out_rx))
        }
        None => {
            let agent = sys::agent().map_err(|e| e.to_string())?;
            agent.terminal(query.cols, query.rows).await.map_err(|e| e.message)
        }
    }
}

async fn session(mut socket: WebSocket, query: TerminalQuery) {
    let (input, mut output) = match open(&query).await {
        Ok(pair) => pair,
        Err(message) => return fail(socket, message).await,
    };
    loop {
        tokio::select! {
            event = output.recv() => match event {
                Some(Event::TermOut { data }) => {
                    let Ok(bytes) = B64.decode(data) else { continue };
                    if socket.send(Message::Binary(bytes.into())).await.is_err() {
                        return;
                    }
                }
                Some(Event::Exit { code }) => {
                    let _ = socket.send(Message::Text(json!({ "type": "exit", "code": code }).to_string().into())).await;
                    break;
                }
                Some(Event::Error { error }) => return fail(socket, error.message).await,
                Some(_) => {}
                None => {
                    let _ = socket.send(Message::Text(json!({ "type": "exit", "code": 1 }).to_string().into())).await;
                    break;
                }
            },
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Text(text))) => match serde_json::from_str::<ClientMessage>(&text) {
                    Ok(ClientMessage::Input { data }) => {
                        if input.send(TermIn::Input { data: B64.encode(data.as_bytes()) }).await.is_err() {
                            break;
                        }
                    }
                    Ok(ClientMessage::Resize { cols, rows }) => {
                        let _ = input.send(TermIn::Resize { cols, rows }).await;
                    }
                    Err(_) => {}
                },
                Some(Ok(Message::Binary(bytes))) => {
                    if input.send(TermIn::Input { data: B64.encode(&bytes) }).await.is_err() {
                        break;
                    }
                }
                // Dropping `input` ends the shell.
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return,
                Some(Ok(_)) => {}
            },
        }
    }
    super::close_gracefully(socket).await;
}

async fn fail(mut socket: WebSocket, message: String) {
    let _ = socket.send(Message::Text(json!({ "type": "error", "message": message }).to_string().into())).await;
    super::close_gracefully(socket).await;
}
