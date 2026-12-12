//! Docker Compose stacks.
//!
//! Feather keeps its own stacks in `<data_dir>/stacks/<name>/docker-compose.yml`.
//! Stacks created elsewhere (ZimaOS/CasaOS, Portainer, the CLI) are found
//! through the compose labels Docker puts on their containers, so migrated apps
//! show up and can be edited and redeployed in place. Deployment runs the
//! `docker compose` CLI and streams its output.

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use axum::{
    Json,
    extract::{
        Path as UrlPath, Query, State, WebSocketUpgrade,
        ws::Message,
    },
    http::StatusCode,
    response::Response,
};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::mpsc,
};

use super::docker::{self, ContainerInfo, LABEL_CONFIG_FILES, LABEL_WORKING_DIR};
use crate::{
    auth::AuthUser,
    compose::{self, AppMeta, Validation, ValidationContext},
    db,
    error::{ApiResult, AppError},
    state::{AppState, StackGuard},
};

#[path = "stack_upgrade.rs"]
mod upgrade;

const COMPOSE_FILE: &str = "docker-compose.yml";
const MAX_COMPOSE_BYTES: usize = 512 * 1024;

// ---------------------------------------------------------------------------
// Locating stacks
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct StackLocation {
    pub name: String,
    pub dir: PathBuf,
    pub file: PathBuf,
    /// Created and stored by Feather (as opposed to discovered from labels).
    pub managed: bool,
}

/// Compose project names: lowercase letters, digits, `-` and `_`.
pub fn valid_stack_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 63
        && name.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

fn check_name(name: &str) -> ApiResult<()> {
    if valid_stack_name(name) {
        Ok(())
    } else {
        Err(AppError::BadRequest(
            "stack names use lowercase letters, digits, '-' and '_' (max 63)".into(),
        ))
    }
}

pub fn managed_location(state: &AppState, name: &str) -> StackLocation {
    let dir = state.cfg.stacks_dir().join(name);
    StackLocation {
        name: name.to_owned(),
        file: dir.join(COMPOSE_FILE),
        dir,
        managed: true,
    }
}

/// Location of a stack discovered from its containers' compose labels.
fn discovered_location(name: &str, containers: &[ContainerInfo]) -> Option<StackLocation> {
    let container = containers
        .iter()
        .find(|c| c.project.as_deref() == Some(name) && c.labels.contains_key(LABEL_CONFIG_FILES))?;
    let file = container
        .labels
        .get(LABEL_CONFIG_FILES)?
        .split(',')
        .next()
        .map(PathBuf::from)?;
    let dir = container
        .labels
        .get(LABEL_WORKING_DIR)
        .map(PathBuf::from)
        .or_else(|| file.parent().map(Path::to_path_buf))?;
    Some(StackLocation {
        name: name.to_owned(),
        dir,
        file,
        managed: false,
    })
}

async fn locate(state: &AppState, name: &str, containers: &[ContainerInfo]) -> ApiResult<StackLocation> {
    check_name(name)?;
    let managed = managed_location(state, name);
    if tokio::fs::try_exists(&managed.file).await.unwrap_or(false) {
        return Ok(managed);
    }
    discovered_location(name, containers).ok_or(AppError::NotFound)
}

/// Containers, or an empty list when Docker is unreachable, so stored stacks
/// can still be listed and edited.
async fn containers_or_empty(state: &AppState) -> (Vec<ContainerInfo>, bool) {
    match state.docker() {
        Ok(docker) => match docker::list_containers(docker).await {
            Ok(list) => (list, true),
            Err(_) => (Vec::new(), false),
        },
        Err(_) => (Vec::new(), false),
    }
}

// ---------------------------------------------------------------------------
// Variables handed to compose
// ---------------------------------------------------------------------------

/// Variables every stack can use: CasaOS conventions (`AppID`, `PUID`, `PGID`,
/// `TZ`) plus Feather's own paths.
pub fn base_vars(state: &AppState, name: &str) -> HashMap<String, String> {
    let cfg = &state.cfg;
    HashMap::from([
        ("AppID".to_owned(), name.to_owned()),
        ("PUID".to_owned(), cfg.puid.to_string()),
        ("PGID".to_owned(), cfg.pgid.to_string()),
        ("TZ".to_owned(), cfg.effective_timezone()),
        ("FEATHER_APP_DATA".to_owned(), cfg.apps_data_dir.join(name).to_string_lossy().into_owned()),
        ("FEATHER_MEDIA".to_owned(), cfg.media_dir.to_string_lossy().into_owned()),
    ])
}

/// Base variables overlaid with the stack's `.env` file, as compose sees them.
async fn stack_vars(state: &AppState, loc: &StackLocation) -> HashMap<String, String> {
    let mut vars = base_vars(state, &loc.name);
    if let Ok(text) = tokio::fs::read_to_string(loc.dir.join(".env")).await {
        vars.extend(parse_env_file(&text));
    }
    vars
}

pub fn parse_env_file(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            let (key, value) = line.strip_prefix("export ").unwrap_or(line).split_once('=')?;
            let value = value.trim();
            let value = value
                .strip_prefix('\'')
                .and_then(|v| v.strip_suffix('\''))
                .or_else(|| value.strip_prefix('"').and_then(|v| v.strip_suffix('"')))
                .unwrap_or(value);
            Some((key.trim().to_owned(), value.to_owned()))
        })
        .collect()
}

/// Render variables as a `.env` file. Values are single-quoted (taken literally).
pub fn render_env_file(vars: &BTreeMap<String, String>) -> ApiResult<String> {
    let mut out = String::from("# Written by Feather OS. Values are passed to docker compose.\n");
    for (key, value) in vars {
        if value.contains('\'') || value.contains('\n') {
            return Err(AppError::BadRequest(format!(
                "{key} may not contain quotes or line breaks"
            )));
        }
        out.push_str(&format!("{key}='{value}'\n"));
    }
    Ok(out)
}

pub fn data_roots(state: &AppState) -> Vec<String> {
    let mut roots = vec![
        "/DATA".to_owned(),
        state.cfg.apps_data_dir.to_string_lossy().into_owned(),
        state.cfg.media_dir.to_string_lossy().into_owned(),
    ];
    roots.dedup();
    roots
}

pub fn validate_text(state: &AppState, text: &str, vars: &HashMap<String, String>) -> Validation {
    let reserved = state.cfg.own_ports();
    let roots = data_roots(state);
    compose::validate(
        text,
        &ValidationContext {
            reserved_ports: &reserved,
            data_roots: &roots,
            vars,
        },
    )
}

/// Host ports a compose file would publish that another container already uses.
pub fn port_conflicts(
    doc: &yaml_serde::Value,
    vars: &HashMap<String, String>,
    containers: &[ContainerInfo],
    stack: &str,
) -> Vec<String> {
    let in_use: HashMap<u16, String> = docker::published_ports(
        &containers
            .iter()
            .filter(|c| c.project.as_deref() != Some(stack))
            .cloned()
            .collect::<Vec<_>>(),
    );
    compose::host_ports(doc, vars)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| {
            in_use
                .get(&p.port)
                .map(|owner| format!("port {} is already used by {}", p.port, owner))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------

/// Write the compose file atomically, keeping the previous version as `.bak`.
pub async fn write_compose(loc: &StackLocation, text: &str) -> ApiResult<()> {
    tokio::fs::create_dir_all(&loc.dir).await?;
    if tokio::fs::try_exists(&loc.file).await.unwrap_or(false) {
        let backup = loc.file.with_extension("yml.bak");
        feather_core::durable::replace(&backup, &tokio::fs::read(&loc.file).await?).await?;
    }
    feather_core::durable::replace(&loc.file, text.as_bytes()).await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// docker compose CLI
// ---------------------------------------------------------------------------

fn compose_command(state: &AppState, loc: &StackLocation) -> Command {
    let mut cmd = Command::new("docker");
    cmd.arg("compose")
        .args(["--ansi", "never", "--progress", "plain"])
        .arg("--project-name")
        .arg(&loc.name)
        .arg("--project-directory")
        .arg(&loc.dir)
        .arg("-f")
        .arg(&loc.file)
        .envs(base_vars(state, &loc.name))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    cmd
}

fn action_steps(action: &str) -> Option<Vec<Vec<&'static str>>> {
    Some(match action {
        "up" => vec![vec!["up", "-d", "--remove-orphans"]],
        "stop" => vec![vec!["stop"]],
        "start" => vec![vec!["start"]],
        "restart" => vec![vec!["restart"]],
        "pull" => vec![vec!["pull"]],
        "update" => vec![vec!["pull"], vec!["up", "-d", "--remove-orphans"]],
        "down" => vec![vec!["down", "--remove-orphans"]],
        _ => return None,
    })
}

fn action_title(action: &str) -> &'static str {
    match action {
        "up" => "Deploy",
        "stop" => "Stop",
        "start" => "Start",
        "restart" => "Restart",
        "pull" => "Download images for",
        "update" => "Update",
        "down" => "Remove containers of",
        _ => "Run",
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum RunEvent {
    Stopped,
    Line { stream: &'static str, text: String },
    Done { code: i32 },
    Error { message: String },
}

/// Run a compose action in the background. The process keeps running if the
/// client disconnects; `events` receives its output while anyone listens.
type PendingAction = (mpsc::Receiver<RunEvent>,tokio::sync::oneshot::Sender<()>);

fn spawn_action(
    state: AppState,
    loc: StackLocation,
    action: &str,
    guard: StackGuard,
    stop: Option<tokio::sync::watch::Receiver<bool>>,
) -> ApiResult<PendingAction> {
    let steps = action_steps(action).ok_or_else(|| AppError::BadRequest(format!("unknown action `{action}`")))?;
    let updating = action=="update";
    let deploying = action=="up";
    let (ready,registered)=tokio::sync::oneshot::channel();
    let (tx, rx) = mpsc::channel(256);
    tokio::spawn(async move {
        let _guard = guard;
        if registered.await.is_err() {return}
        let mut code = 0;
        for args in steps {
            if stop.as_ref().is_some_and(|s| *s.borrow()) {
                let _ = tx.send(RunEvent::Stopped).await;
                return;
            }
            let _ = tx
                .send(RunEvent::Line {
                    stream: "info",
                    text: format!("$ docker compose {}", args.join(" ")),
                })
                .await;
            let result = if updating && args[0]=="up" {
                upgrade::deploy(&state,&loc,&tx).await
            } else {
                run_step(&state, &loc, &args, &tx).await
            };
            match result {
                Ok(0) => {}
                Ok(failed) => {
                    code = failed;
                    break;
                }
                Err(message) => {
                    let _ = tx.send(RunEvent::Error { message }).await;
                    return;
                }
            }
        }
        if deploying && code == 0 && let Err(err)=upgrade::remember(&state,&loc).await {
            let _=tx.send(RunEvent::Error{message:err.to_string()}).await;
            return;
        }
        let _ = tx.send(RunEvent::Done { code }).await;
    });
    Ok((rx,ready))
}

async fn run_step(
    state: &AppState,
    loc: &StackLocation,
    args: &[&str],
    tx: &mpsc::Sender<RunEvent>,
) -> Result<i32, String> {
    let mut child = compose_command(state, loc)
        .args(args)
        .spawn()
        .map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => "the docker CLI is not installed on this server".to_owned(),
            _ => format!("cannot start docker compose: {err}"),
        })?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let forward = |reader: Option<_>, stream: &'static str| {
        let tx = tx.clone();
        async move {
            let Some(reader) = reader else { return };
            let mut lines = BufReader::new(reader).lines();
            while let Ok(Some(text)) = lines.next_line().await {
                let _ = tx.send(RunEvent::Line { stream, text }).await;
            }
        }
    };
    let (_, _, status) = tokio::join!(
        forward(stdout.map(|s| Box::new(s) as Box<dyn tokio::io::AsyncRead + Unpin + Send>), "stdout"),
        forward(stderr.map(|s| Box::new(s) as Box<dyn tokio::io::AsyncRead + Unpin + Send>), "stderr"),
        child.wait()
    );
    status
        .map(|s| s.code().unwrap_or(-1))
        .map_err(|err| format!("docker compose failed: {err}"))
}

/// Authoritative validation with `docker compose config`, when available.
async fn compose_config_check(state: &AppState, loc: &StackLocation, text: &str) -> Result<(), String> {
    let mut cmd = Command::new("docker");
    cmd.arg("compose")
        .arg("--project-name")
        .arg(&loc.name)
        .arg("--project-directory")
        .arg(if loc.dir.exists() { loc.dir.clone() } else { state.cfg.data_dir.clone() })
        .args(["-f", "-", "config", "--quiet"])
        .envs(base_vars(state, &loc.name))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|_| String::new())?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes()).await;
    }
    let output = tokio::time::timeout(Duration::from_secs(20), child.wait_with_output())
        .await
        .map_err(|_| "docker compose config timed out".to_owned())?
        .map_err(|err| err.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

async fn full_validation(state: &AppState, loc: &StackLocation, text: &str) -> Validation {
    let vars = stack_vars(state, loc).await;
    let mut report = validate_text(state, text, &vars);
    if report.valid {
        match compose_config_check(state, loc, text).await {
            Ok(()) => {}
            Err(message) if message.is_empty() => report
                .warnings
                .push("Docker Compose is not installed, so only the file structure was checked".into()),
            Err(message) => {
                report.errors.push(message);
                report.valid = false;
            }
        }
    }
    report
}

// ---------------------------------------------------------------------------
// Wire format
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StackSummary {
    pub name: String,
    pub managed: bool,
    pub compose_path: Option<String>,
    /// running, partial, stopped or not_deployed.
    pub state: &'static str,
    pub app: AppMeta,
    pub containers: Vec<ContainerInfo>,
}

fn stack_state(containers: &[ContainerInfo]) -> &'static str {
    let running = containers.iter().filter(|c| c.state == "running").count();
    match (containers.len(), running) {
        (0, _) => "not_deployed",
        (total, r) if r == total => "running",
        (_, 0) => "stopped",
        _ => "partial",
    }
}

async fn read_meta(path: &Path) -> AppMeta {
    match tokio::fs::read_to_string(path).await {
        Ok(text) => compose::parse(&text).map(|doc| compose::app_meta(&doc)).unwrap_or_default(),
        Err(_) => AppMeta::default(),
    }
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// `GET /api/stacks` — every compose project: Feather's and discovered ones.
pub async fn list(_user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Vec<StackSummary>>> {
    let (containers, _) = containers_or_empty(&state).await;

    let mut by_project: BTreeMap<String, Vec<ContainerInfo>> = BTreeMap::new();
    for c in &containers {
        if let Some(project) = &c.project {
            by_project.entry(project.clone()).or_default().push(c.clone());
        }
    }
    if let Ok(mut dir) = tokio::fs::read_dir(state.cfg.stacks_dir()).await {
        while let Ok(Some(entry)) = dir.next_entry().await {
            let name = entry.file_name().to_string_lossy().into_owned();
            if valid_stack_name(&name) && entry.path().join(COMPOSE_FILE).is_file() {
                by_project.entry(name).or_default();
            }
        }
    }

    let mut stacks = Vec::with_capacity(by_project.len());
    for (name, mut members) in by_project {
        let managed = managed_location(&state, &name);
        let location = if managed.file.is_file() {
            Some(managed)
        } else {
            discovered_location(&name, &containers)
        };
        let app = match &location {
            Some(loc) => read_meta(&loc.file).await,
            None => AppMeta::default(),
        };
        members.sort_by(|a, b| a.service.cmp(&b.service));
        stacks.push(StackSummary {
            state: stack_state(&members),
            managed: location.as_ref().is_some_and(|l| l.managed),
            compose_path: location.map(|l| l.file.to_string_lossy().into_owned()),
            name,
            app,
            containers: members,
        });
    }
    Ok(Json(stacks))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StackDetail {
    #[serde(flatten)]
    summary: StackSummary,
    compose: String,
    writable: bool,
}

/// `GET /api/stacks/{name}` — summary plus the compose file text.
pub async fn get(
    user: AuthUser,
    State(state): State<AppState>,
    UrlPath(name): UrlPath<String>,
) -> ApiResult<Json<StackDetail>> {
    let (containers, _) = containers_or_empty(&state).await;
    let loc = locate(&state, &name, &containers).await?;
    let compose = tokio::fs::read_to_string(&loc.file).await.map_err(|err| {
        AppError::BadRequest(format!("cannot read {}: {err}", loc.file.display()))
    })?;
    let members: Vec<ContainerInfo> = containers
        .into_iter()
        .filter(|c| c.project.as_deref() == Some(name.as_str()))
        .collect();
    let writable = user.role == "admin"
        && std::fs::metadata(&loc.file).map(|m| !m.permissions().readonly()).unwrap_or(false);
    Ok(Json(StackDetail {
        summary: StackSummary {
            state: stack_state(&members),
            app: compose::parse(&compose).map(|d| compose::app_meta(&d)).unwrap_or_default(),
            managed: loc.managed,
            compose_path: Some(loc.file.to_string_lossy().into_owned()),
            name,
            containers: members,
        },
        compose,
        writable,
    }))
}

#[derive(Deserialize)]
pub struct ComposeBody {
    compose: String,
}

/// `POST /api/stacks/{name}/validate`
pub async fn validate(
    _user: AuthUser,
    State(state): State<AppState>,
    UrlPath(name): UrlPath<String>,
    Json(body): Json<ComposeBody>,
) -> ApiResult<Json<Validation>> {
    check_name(&name)?;
    let (containers, _) = containers_or_empty(&state).await;
    let loc = locate(&state, &name, &containers)
        .await
        .unwrap_or_else(|_| managed_location(&state, &name));
    Ok(Json(full_validation(&state, &loc, &body.compose).await))
}

/// `PUT /api/stacks/{name}` — create or update the compose file. Responds 400
/// with the validation report when the file is invalid.
pub async fn save(
    user: AuthUser,
    State(state): State<AppState>,
    UrlPath(name): UrlPath<String>,
    Json(body): Json<ComposeBody>,
) -> ApiResult<(StatusCode, Json<Validation>)> {
    user.require_admin()?;
    check_name(&name)?;
    if body.compose.len() > MAX_COMPOSE_BYTES {
        return Err(AppError::BadRequest("the compose file is too large".into()));
    }
    let (containers, _) = containers_or_empty(&state).await;
    let existing = locate(&state, &name, &containers).await.ok();
    let created = existing.is_none();
    let loc = existing.unwrap_or_else(|| managed_location(&state, &name));

    let report = full_validation(&state, &loc, &body.compose).await;
    if !report.valid {
        return Ok((StatusCode::BAD_REQUEST, Json(report)));
    }
    let _guard = state.lock_stack(&name)?;
    if created {feather_core::volumes::require(&state.cfg.apps_data_dir.join(&name),false)?;}
    // Snapshot the previous compose revision into SQLite for 1-click rollback (M7).
    if let Ok(prev) = tokio::fs::read_to_string(&loc.file).await {
        let prev_env = tokio::fs::read_to_string(loc.dir.join(".env")).await.unwrap_or_default();
        let _ = record_revision(&state, &name, &prev, &prev_env, "Before update", &user.username).await;
    }
    upgrade::before_edit(&state, &loc).await?;
    write_compose(&loc, &body.compose).await?;
    if created {
        tokio::fs::create_dir_all(state.cfg.apps_data_dir.join(&name)).await.ok();
        let _ = record_revision(&state, &name, &body.compose, "", "Initial revision", &user.username).await;
    }
    db::audit(
        &state.db,
        Some(&user.username),
        if created { "stack.create" } else { "stack.update" },
        Some(&name),
        None,
    )
    .await;
    Ok((if created { StatusCode::CREATED } else { StatusCode::OK }, Json(report)))
}

#[derive(Deserialize)]
pub struct DeleteQuery {
    /// Also delete `<apps_data_dir>/<name>` (the app's own data).
    #[serde(default, rename = "purgeData")]
    purge_data: bool,
}

/// `DELETE /api/stacks/{name}?purgeData=` — `docker compose down`, then remove
/// Feather's copy of the stack. App data is kept unless `purgeData=true`.
pub async fn remove(
    user: AuthUser,
    State(state): State<AppState>,
    UrlPath(name): UrlPath<String>,
    Query(query): Query<DeleteQuery>,
) -> ApiResult<StatusCode> {
    user.require_admin()?;
    let (containers, docker_up) = containers_or_empty(&state).await;
    let loc = locate(&state, &name, &containers).await?;
    let guard = state.lock_stack(&name)?;

    let has_containers = containers.iter().any(|c| c.project.as_deref() == Some(name.as_str()));
    if has_containers {
        if !docker_up {
            return Err(AppError::Unavailable("Docker is not reachable; cannot stop the stack".into()));
        }
        let (mut events,ready) = spawn_action(state.clone(), loc.clone(), "down", guard, None)?;
        let _=ready.send(());
        let mut failure = None;
        while let Some(event) = events.recv().await {
            match event {
                RunEvent::Done { code } if code != 0 => failure = Some(format!("docker compose down exited with {code}")),
                RunEvent::Error { message } => failure = Some(message),
                _ => {}
            }
        }
        if let Some(message) = failure {
            return Err(AppError::Internal(anyhow::anyhow!(message)));
        }
    } else {
        drop(guard);
    }

    if loc.managed {
        tokio::fs::remove_dir_all(&loc.dir).await.ok();
    }
    if query.purge_data {
        let data = state.cfg.apps_data_dir.join(&name);
        if data.starts_with(&state.cfg.apps_data_dir) && data != state.cfg.apps_data_dir {
            tokio::fs::remove_dir_all(&data).await.ok();
        }
    }
    db::audit(
        &state.db,
        Some(&user.username),
        "stack.remove",
        Some(&format!("{name} (data {})", if query.purge_data { "deleted" } else { "kept" })),
        None,
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct RunQuery {
    action: String,
}

/// `GET /api/stacks/{name}/run?action=up|start|stop|restart|pull|update|down`
/// (WebSocket). Streams `RunEvent`s as JSON.
pub async fn run(
    user: AuthUser,
    State(state): State<AppState>,
    UrlPath(name): UrlPath<String>,
    Query(query): Query<RunQuery>,
    upgrade: WebSocketUpgrade,
) -> ApiResult<Response> {
    user.require_admin()?;
    if action_steps(&query.action).is_none() {
        return Err(AppError::BadRequest(format!("unknown action `{}`", query.action)));
    }
    // Remaining checks run after the upgrade so their reason reaches the client
    // as an `error` event instead of a bare failed handshake.
    Ok(upgrade.on_upgrade(move |mut socket| async move {
        let (signal, stop) = tokio::sync::watch::channel(false);
        let cancellable = query.action == "update";
        match prepare_run(&state, &name, &query.action, cancellable.then_some(stop)).await {
            Ok((events,ready)) => {
                db::audit(&state.db, Some(&user.username), &format!("stack.{}", query.action), Some(&name), None)
                    .await;
                let title = format!("{} {name}", action_title(&query.action));
                let followed = match state.jobs.start_controlled(&format!("stack.{}", query.action), &title, Some(&name), Some(&user.username), events, cancellable.then_some(signal)).await {
                    Ok(id) => {let _=ready.send(());state.jobs.follow(&id).await},
                    Err(err) => Err(err),
                };
                match followed {
                    Ok(Some(rx)) => super::jobs::forward(socket, rx).await,
                    Ok(None) | Err(_) => super::close_gracefully(socket).await,
                }
            }
            Err(err) => {
                let event = RunEvent::Error { message: err.to_string() };
                if let Ok(text) = serde_json::to_string(&event) {
                    let _ = socket.send(Message::Text(text.into())).await;
                }
                super::close_gracefully(socket).await;
            }
        }
    }))
}

async fn prepare_run(state: &AppState, name: &str, action: &str, stop: Option<tokio::sync::watch::Receiver<bool>>) -> ApiResult<PendingAction> {
    let docker = state.docker()?;
    let containers = docker::list_containers(docker).await?;
    let loc = locate(state, name, &containers).await?;

    if matches!(action,"up"|"start"|"restart"|"update") {
        let text=tokio::fs::read_to_string(&loc.file).await?;
        let doc=compose::parse(&text).map_err(AppError::BadRequest)?;
        for bind in compose::host_paths(&doc,&stack_vars(state,&loc).await) {
            feather_core::volumes::require(&loc.dir.join(bind),true)?;
        }
        for c in containers.iter().filter(|c| c.project.as_deref()==Some(name)) {
            for mount in docker.inspect_container(&c.id,None).await?.mounts.unwrap_or_default() {
                if let Some(source)=mount.source {
                    feather_core::volumes::require(Path::new(&source),true)?;
                }
            }
        }
    }
    // Refuse to start a stack whose ports are taken by another container.
    if matches!(action, "up" | "update" | "start") {
        let text = tokio::fs::read_to_string(&loc.file).await?;
        if let Ok(doc) = compose::parse(&text) {
            let vars = stack_vars(state, &loc).await;
            let conflicts = port_conflicts(&doc, &vars, &containers, name);
            if !conflicts.is_empty() {
                return Err(AppError::Conflict(conflicts.join("; ")));
            }
        }
    }

    let guard = state.lock_stack(name)?;
    spawn_action(state.clone(), loc, action, guard, stop)
}

// ---------------------------------------------------------------------------
// App Permission Sheet, Revisions, Rollback, Resource Limits & Digest Pinning (M7)
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct StackRevisionSummary {
    pub id: i64,
    pub note: Option<String>,
    pub created_by: Option<String>,
    pub created_at: i64,
}

async fn record_revision(
    state: &AppState,
    stack_name: &str,
    compose_text: &str,
    env_text: &str,
    note: &str,
    username: &str,
) -> Result<i64, sqlx::Error> {
    let res = sqlx::query(
        "INSERT INTO stack_revisions (stack_name, compose, env_text, note, created_by, created_at)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(stack_name)
    .bind(compose_text)
    .bind(env_text)
    .bind(note)
    .bind(username)
    .bind(db::now())
    .execute(&state.db)
    .await?;
    Ok(res.last_insert_rowid())
}

/// `GET /api/stacks/{name}/security` — permission sheet + revision history.
pub async fn security_info(
    _user: AuthUser,
    State(state): State<AppState>,
    UrlPath(name): UrlPath<String>,
) -> ApiResult<Json<serde_json::Value>> {
    let (containers, _) = containers_or_empty(&state).await;
    let loc = locate(&state, &name, &containers).await?;
    let compose_text = tokio::fs::read_to_string(&loc.file)
        .await
        .map_err(|e| AppError::BadRequest(format!("cannot read compose: {e}")))?;
    let vars = stack_vars(&state, &loc).await;
    let roots = vec![
        state.cfg.files_root.to_string_lossy().into_owned(),
        state.cfg.apps_data_dir.to_string_lossy().into_owned(),
    ];
    let permissions = compose::analyze_permissions(&compose_text, &vars, &roots)
        .map_err(AppError::BadRequest)?;
    let revisions: Vec<StackRevisionSummary> = sqlx::query_as(
        "SELECT id, note, created_by, created_at FROM stack_revisions WHERE stack_name = ? ORDER BY id DESC LIMIT 25",
    )
    .bind(&name)
    .fetch_all(&state.db)
    .await?;

    Ok(Json(serde_json::json!({
        "permissions": permissions,
        "revisions": revisions,
    })))
}

/// `POST /api/stacks/{name}/rollback/{rev_id}` — restore a prior compose revision.
pub async fn rollback_revision(
    user: AuthUser,
    State(state): State<AppState>,
    UrlPath((name, rev_id)): UrlPath<(String, i64)>,
) -> ApiResult<Json<serde_json::Value>> {
    user.require_admin()?;
    check_name(&name)?;
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT compose, env_text FROM stack_revisions WHERE id = ? AND stack_name = ?",
    )
    .bind(rev_id)
    .bind(&name)
    .fetch_optional(&state.db)
    .await?;
    let Some((target_compose, target_env)) = row else {
        return Err(AppError::NotFound);
    };
    let (containers, _) = containers_or_empty(&state).await;
    let loc = locate(&state, &name, &containers)
        .await
        .unwrap_or_else(|_| managed_location(&state, &name));
    let _guard = state.lock_stack(&name)?;

    if let Ok(prev) = tokio::fs::read_to_string(&loc.file).await {
        let prev_env = tokio::fs::read_to_string(loc.dir.join(".env")).await.unwrap_or_default();
        let _ = record_revision(&state, &name, &prev, &prev_env, &format!("Before rollback to #{rev_id}"), &user.username).await;
    }
    upgrade::before_edit(&state, &loc).await?;
    write_compose(&loc, &target_compose).await?;
    if !target_env.is_empty() {
        feather_core::durable::replace(&loc.dir.join(".env"),target_env.as_bytes()).await?;
    }
    db::audit(&state.db, Some(&user.username), "stack.rollback", Some(&format!("{name} -> rev #{rev_id}")), None).await;
    Ok(Json(serde_json::json!({ "rolledBackTo": rev_id })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitsBody {
    service: String,
    mem_limit: Option<String>,
    cpus: Option<f64>,
}

/// `POST /api/stacks/{name}/limits` — set memory and CPU limits on a service.
pub async fn set_limits(
    user: AuthUser,
    State(state): State<AppState>,
    UrlPath(name): UrlPath<String>,
    Json(body): Json<LimitsBody>,
) -> ApiResult<Json<serde_json::Value>> {
    user.require_admin()?;
    let (containers, _) = containers_or_empty(&state).await;
    let loc = locate(&state, &name, &containers).await?;
    let _guard = state.lock_stack(&name)?;
    let prev = tokio::fs::read_to_string(&loc.file)
        .await
        .map_err(|e| AppError::BadRequest(format!("cannot read compose: {e}")))?;
    let updated = compose::apply_resource_limits(&prev, &body.service, body.mem_limit.as_deref(), body.cpus)
        .map_err(AppError::BadRequest)?;
    let prev_env = tokio::fs::read_to_string(loc.dir.join(".env")).await.unwrap_or_default();
    let _ = record_revision(&state, &name, &prev, &prev_env, &format!("Before limits on {}", body.service), &user.username).await;
    upgrade::before_edit(&state, &loc).await?;
    write_compose(&loc, &updated).await?;
    db::audit(&state.db, Some(&user.username), "stack.limits_updated", Some(&format!("{name}/{}", body.service)), None).await;
    Ok(Json(serde_json::json!({ "ok": true, "compose": updated })))
}

#[derive(Deserialize, Default)]
pub struct PinDigestsBody {
    #[serde(default)]
    digests: HashMap<String, String>,
}

/// `POST /api/stacks/{name}/pin-digests` — pin service images to immutable `@sha256:...` digests.
pub async fn pin_digests(
    user: AuthUser,
    State(state): State<AppState>,
    UrlPath(name): UrlPath<String>,
    Json(body): Json<PinDigestsBody>,
) -> ApiResult<Json<serde_json::Value>> {
    user.require_admin()?;
    let (containers, _) = containers_or_empty(&state).await;
    let loc = locate(&state, &name, &containers).await?;
    let _guard = state.lock_stack(&name)?;
    let prev = tokio::fs::read_to_string(&loc.file)
        .await
        .map_err(|e| AppError::BadRequest(format!("cannot read compose: {e}")))?;

    let mut digests = body.digests;
    // Also resolve digests from local Docker images when Docker is connected.
    if let Ok(docker) = state.docker()
        && let Ok(images) = docker.list_images(None::<bollard::query_parameters::ListImagesOptions>).await
    {
        for img in images {
            if let Some(repo_digest) = img.repo_digests.first()
                && let Some((_, d)) = repo_digest.split_once('@')
            {
                for tag in &img.repo_tags {
                    digests.entry(tag.clone()).or_insert_with(|| d.to_owned());
                }
            }
        }
    }

    let (updated, count) = compose::pin_image_digests(&prev, &digests).map_err(AppError::BadRequest)?;
    if count > 0 {
        let prev_env = tokio::fs::read_to_string(loc.dir.join(".env")).await.unwrap_or_default();
        let _ = record_revision(&state, &name, &prev, &prev_env, "Before digest pinning", &user.username).await;
        upgrade::before_edit(&state, &loc).await?;
        write_compose(&loc, &updated).await?;
        db::audit(&state.db, Some(&user.username), "stack.digests_pinned", Some(&format!("{name} ({count})")), None).await;
    }
    Ok(Json(serde_json::json!({ "pinned": count, "compose": updated })))
}

/// `POST /api/stacks/preview-permissions` — derive an App Permission Sheet from any compose YAML before installing (Wave 2).
pub async fn preview_permissions(
    _user: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<ComposeBody>,
) -> ApiResult<Json<serde_json::Value>> {
    let roots = vec![
        state.cfg.files_root.to_string_lossy().into_owned(),
        state.cfg.apps_data_dir.to_string_lossy().into_owned(),
    ];
    let vars = base_vars(&state, "preview");
    let sheet = compose::analyze_permissions(&body.compose, &vars, &roots)
        .map_err(AppError::BadRequest)?;
    Ok(Json(serde_json::json!({ "permissions": sheet })))
}

/// `GET /api/stacks/{name}/export-bundle` — portable offline app bundle (compose + .env + metadata) (Wave 2).
pub async fn export_bundle(
    user: AuthUser,
    State(state): State<AppState>,
    UrlPath(name): UrlPath<String>,
) -> ApiResult<axum::response::Response> {
    use axum::{http::header, response::IntoResponse};
    user.require_admin()?;
    let (containers, _) = containers_or_empty(&state).await;
    let loc = locate(&state, &name, &containers).await?;
    let compose_text = tokio::fs::read_to_string(&loc.file)
        .await
        .map_err(|e| AppError::BadRequest(format!("cannot read compose: {e}")))?;
    let env_text = tokio::fs::read_to_string(loc.dir.join(".env")).await.unwrap_or_default();
    let payload = serde_json::json!({
        "format": "feather-app-bundle",
        "version": 1,
        "stack": name,
        "exportedAt": db::now(),
        "exportedBy": user.username,
        "compose": compose_text,
        "env": env_text,
    });
    let body = serde_json::to_string_pretty(&payload).map_err(|e| AppError::Internal(e.into()))?;
    let disp = format!("attachment; filename=\"feather-app-{name}.json\"");
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/json; charset=utf-8".to_owned()),
            (header::CONTENT_DISPOSITION, disp),
        ],
        body,
    )
        .into_response())
}

pub async fn image_preview(user: AuthUser, State(state): State<AppState>, UrlPath(name): UrlPath<String>) -> ApiResult<Json<serde_json::Value>> {
    user.require_admin()?;
    let docker = state.docker()?;
    let containers = docker::list_containers(docker).await?;
    let loc = locate(&state,&name,&containers).await?;
    let text = tokio::fs::read_to_string(&loc.file).await?;
    let sheet = compose::analyze_permissions(&text,&stack_vars(&state,&loc).await,&[state.cfg.files_root.display().to_string()])
        .map_err(AppError::BadRequest)?;
    let mut images = Vec::new();
    for svc in &sheet.services {
        let Some(reference) = &svc.image else {continue};
        let mut current = Vec::new();
        for container in containers.iter().filter(|c| c.project.as_deref()==Some(&name) && c.service.as_deref()==Some(&svc.service)) {
            if let Some(id) = docker.inspect_container(&container.id,None).await?.image {
                let inspected = docker.inspect_image(&id, None::<bollard::query_parameters::InspectImageOptions>).await?;
                current.extend(inspected.repo_digests.unwrap_or_default());
            }
        }
        current.sort();
        current.dedup();
        let candidate = tokio::time::timeout(Duration::from_secs(8), docker.inspect_registry_image(reference,None))
            .await.ok().and_then(Result::ok).and_then(|manifest| manifest.descriptor.digest);
        images.push(serde_json::json!({"service":svc.service,"reference":reference,"installed":current,"candidate":candidate}));
    }
    Ok(Json(serde_json::json!({"images":images,"permissions":sheet.permissions})))
}

pub async fn preview_changes(user: AuthUser, State(state): State<AppState>, UrlPath(name): UrlPath<String>,
    Json(body): Json<ComposeBody>) -> ApiResult<Json<serde_json::Value>> {
    user.require_admin()?;
    let (containers, _) = containers_or_empty(&state).await;
    let loc = locate(&state, &name, &containers).await?;
    let current = tokio::fs::read_to_string(&loc.file).await?;
    let vars = stack_vars(&state,&loc).await;
    let before = compose::upgrade_fields(&current,&vars).map_err(AppError::BadRequest)?;
    let after = compose::upgrade_fields(&body.compose,&vars).map_err(AppError::BadRequest)?;
    let keys: std::collections::BTreeSet<_> = before.keys().chain(after.keys()).collect();
    let changes: Vec<_> = keys.into_iter().filter(|k| before.get(*k)!=after.get(*k))
        .map(|k| serde_json::json!({"field":k,"before":before.get(k),"after":after.get(k)})).collect();
    let persistent = after.keys().chain(before.keys()).any(|k| k.ends_with(" / volumes"));
    Ok(Json(serde_json::json!({"changes":changes,"persistent":persistent})))
}

pub async fn recovery_coverage(user: AuthUser, State(state): State<AppState>, UrlPath(name): UrlPath<String>) -> ApiResult<Json<serde_json::Value>> {
    user.require_admin()?;
    check_name(&name)?;
    let docker = state.docker()?;
    let containers = docker::list_containers(docker).await?;
    let mut mounts = std::collections::BTreeSet::new();
    for c in containers.iter().filter(|c| c.project.as_deref()==Some(&name)) {
        let details = docker.inspect_container(&c.id,None).await?;
        for m in details.mounts.unwrap_or_default() {
            if let Some(source) = m.source && !source.is_empty() {
                mounts.insert(source);
            }
        }
    }
    let jobs: Vec<(String,String)> = sqlx::query_as("SELECT name,source_paths FROM backup_jobs WHERE enabled=1").fetch_all(&state.db).await?;
    let drills: Vec<(i64,String)> = sqlx::query_as("SELECT finished_at,verified_paths FROM backup_runs WHERE kind='drill' AND status='success' AND verified_paths IS NOT NULL ORDER BY finished_at DESC").fetch_all(&state.db).await?;
    let includes = |json: &str, path: &str| serde_json::from_str::<Vec<String>>(json).unwrap_or_default().iter().any(|root| Path::new(path).starts_with(root));
    let rows: Vec<_> = mounts.iter().map(|mount| {
        let jobs: Vec<_> = jobs.iter().filter(|(_,paths)| includes(paths,mount)).map(|(name,_)|name).collect();
        let last = drills.iter().find(|(_,paths)| includes(paths,mount)).map(|(ts,_)|ts);
        serde_json::json!({"mount":mount,"jobs":jobs,"lastDrill":last})
    }).collect();
    Ok(Json(serde_json::json!({"folders":rows})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stack_names() {
        assert!(valid_stack_name("jellyfin"));
        assert!(valid_stack_name("home-assistant_2"));
        assert!(!valid_stack_name("Jellyfin"));
        assert!(!valid_stack_name("-x"));
        assert!(!valid_stack_name("../etc"));
        assert!(!valid_stack_name(""));
    }

    #[test]
    fn env_files_roundtrip() {
        let vars = BTreeMap::from([
            ("APP_PORT".to_owned(), "8096".to_owned()),
            ("SECRET".to_owned(), "a$b c".to_owned()),
        ]);
        let text = render_env_file(&vars).unwrap();
        let parsed = parse_env_file(&text);
        assert_eq!(parsed.get("SECRET").map(String::as_str), Some("a$b c"));
        assert_eq!(parsed.get("APP_PORT").map(String::as_str), Some("8096"));
        let bad = BTreeMap::from([("X".to_owned(), "it's".to_owned())]);
        assert!(render_env_file(&bad).is_err());
    }

    #[test]
    fn states() {
        let c = |state: &str| ContainerInfo {
            id: String::new(),
            name: String::new(),
            image: String::new(),
            state: state.into(),
            status: String::new(),
            created: 0,
            ports: vec![],
            project: None,
            service: None,
            labels: Default::default(),
        };
        assert_eq!(stack_state(&[]), "not_deployed");
        assert_eq!(stack_state(&[c("running"), c("running")]), "running");
        assert_eq!(stack_state(&[c("running"), c("exited")]), "partial");
        assert_eq!(stack_state(&[c("exited")]), "stopped");
    }
}
