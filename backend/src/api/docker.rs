//! Docker Engine integration over `/var/run/docker.sock` (bollard).
//!
//! Containers: list, inspect, start/stop/restart/remove, live logs.
//! Images: list, remove, pull with a live progress stream.

use std::collections::HashMap;

use axum::{
    Json,
    extract::{
        Path, Query, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::StatusCode,
    response::Response,
};
use bollard::{
    Docker,
    container::LogOutput,
    query_parameters::{
        CreateImageOptionsBuilder, ListContainersOptionsBuilder, ListImagesOptionsBuilder,
        LogsOptionsBuilder, RemoveContainerOptionsBuilder, RemoveImageOptionsBuilder,
        RestartContainerOptionsBuilder, StopContainerOptionsBuilder,
    },
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    state::AppState,
};

pub const LABEL_PROJECT: &str = "com.docker.compose.project";
pub const LABEL_SERVICE: &str = "com.docker.compose.service";
pub const LABEL_CONFIG_FILES: &str = "com.docker.compose.project.config_files";
pub const LABEL_WORKING_DIR: &str = "com.docker.compose.project.working_dir";

// ---------------------------------------------------------------------------
// Wire format
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContainerInfo {
    pub id: String,
    pub name: String,
    pub image: String,
    /// created, running, paused, restarting, exited, removing or dead.
    pub state: String,
    /// Human status from Docker, e.g. "Up 3 hours (healthy)".
    pub status: String,
    pub created: i64,
    pub ports: Vec<PortInfo>,
    pub project: Option<String>,
    pub service: Option<String>,
    #[serde(skip)]
    pub labels: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PortInfo {
    pub ip: Option<String>,
    pub private: u16,
    pub public: Option<u16>,
    pub protocol: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageInfo {
    pub id: String,
    pub tags: Vec<String>,
    pub size: i64,
    pub created: i64,
    pub containers: i64,
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

/// Every container (running or not), newest first.
pub async fn list_containers(docker: &Docker) -> ApiResult<Vec<ContainerInfo>> {
    let options = ListContainersOptionsBuilder::default().all(true).build();
    let mut containers: Vec<ContainerInfo> = docker
        .list_containers(Some(options))
        .await?
        .into_iter()
        .map(|c| {
            let labels = c.labels.unwrap_or_default();
            let mut ports: Vec<PortInfo> = c
                .ports
                .unwrap_or_default()
                .into_iter()
                .map(|p| PortInfo {
                    ip: p.ip.filter(|ip| !ip.is_empty()),
                    private: p.private_port,
                    public: p.public_port,
                    protocol: p.typ.map(|t| t.to_string()).unwrap_or_else(|| "tcp".into()),
                })
                .collect();
            // Docker reports IPv4 and IPv6 bindings separately; keep one of each port.
            ports.sort_by_key(|p| (p.public, p.private, p.protocol.clone()));
            ports.dedup_by(|a, b| a.public == b.public && a.private == b.private && a.protocol == b.protocol);
            ContainerInfo {
                id: c.id.unwrap_or_default(),
                name: c
                    .names
                    .and_then(|n| n.into_iter().next())
                    .map(|n| n.trim_start_matches('/').to_owned())
                    .unwrap_or_default(),
                image: c.image.unwrap_or_default(),
                state: c.state.map(|s| s.to_string()).unwrap_or_else(|| "unknown".into()),
                status: c.status.unwrap_or_default(),
                created: c.created.unwrap_or_default(),
                ports,
                project: labels.get(LABEL_PROJECT).cloned(),
                service: labels.get(LABEL_SERVICE).cloned(),
                labels,
            }
        })
        .collect();
    containers.sort_by_key(|c| std::cmp::Reverse(c.created));
    Ok(containers)
}

/// Host ports already published by any container.
pub fn published_ports(containers: &[ContainerInfo]) -> HashMap<u16, String> {
    containers
        .iter()
        .flat_map(|c| c.ports.iter().filter_map(|p| p.public.map(|port| (port, c.name.clone()))))
        .collect()
}

fn validate_container_id(id: &str) -> ApiResult<()> {
    let ok = !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if ok {
        Ok(())
    } else {
        Err(AppError::BadRequest("invalid container id".into()))
    }
}

/// Split `repo/name:tag` (or `name@sha256:…`) into the image and tag Docker expects.
fn split_image_reference(reference: &str) -> (String, String) {
    if reference.contains('@') {
        return (reference.to_owned(), String::new());
    }
    let last_segment = reference.rsplit('/').next().unwrap_or(reference);
    match last_segment.rfind(':') {
        Some(idx) => {
            let split_at = reference.len() - last_segment.len() + idx;
            (reference[..split_at].to_owned(), reference[split_at + 1..].to_owned())
        }
        None => (reference.to_owned(), "latest".to_owned()),
    }
}

fn valid_image_reference(reference: &str) -> bool {
    !reference.is_empty()
        && reference.len() <= 255
        && reference
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | ':' | '.' | '_' | '-' | '@'))
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// `GET /api/docker/info`
pub async fn info(_user: AuthUser, State(state): State<AppState>) -> Json<Value> {
    let Ok(docker) = state.docker() else {
        return Json(json!({ "available": false, "error": "Docker client is not configured" }));
    };
    match docker.version().await {
        Ok(version) => Json(json!({
            "available": true,
            "version": version.version,
            "apiVersion": version.api_version,
            "os": version.os,
            "arch": version.arch,
        })),
        Err(err) => Json(json!({ "available": false, "error": AppError::from(err).to_string() })),
    }
}

/// `GET /api/docker/containers`
pub async fn containers(_user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Vec<ContainerInfo>>> {
    Ok(Json(list_containers(state.docker()?).await?))
}

/// `GET /api/docker/containers/{id}` — full `docker inspect` output.
pub async fn inspect(
    _user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    validate_container_id(&id)?;
    let details = state.docker()?.inspect_container(&id, None).await?;
    Ok(Json(serde_json::to_value(details).map_err(anyhow::Error::from)?))
}

/// `POST /api/docker/containers/{id}/{action}` — start, stop or restart.
pub async fn container_action(
    user: AuthUser,
    State(state): State<AppState>,
    Path((id, action)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    user.require_admin()?;
    validate_container_id(&id)?;
    let docker = state.docker()?;
    if matches!(action.as_str(),"start"|"restart") {
        for mount in docker.inspect_container(&id,None).await?.mounts.unwrap_or_default() {
            if let Some(source) = mount.source {
                feather_core::volumes::require(std::path::Path::new(&source),true)?;
            }
        }
    }
    let result = match action.as_str() {
        "start" => docker.start_container(&id, None).await.map(|_| ()),
        "stop" => docker
            .stop_container(&id, Some(StopContainerOptionsBuilder::default().t(20).build()))
            .await
            .map(|_| ()),
        "restart" => docker
            .restart_container(&id, Some(RestartContainerOptionsBuilder::default().t(20).build()))
            .await,
        _ => return Err(AppError::NotFound),
    };
    match result {
        Ok(()) => {}
        // 304: already in the requested state.
        Err(bollard::errors::Error::DockerResponseServerError { status_code: 304, .. }) => {}
        Err(err) => return Err(err.into()),
    }
    db::audit(&state.db, Some(&user.username), &format!("container.{action}"), Some(&id), None).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct RemoveQuery {
    #[serde(default)]
    force: bool,
    #[serde(default)]
    volumes: bool,
}

/// `DELETE /api/docker/containers/{id}?force=&volumes=`
pub async fn remove_container(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RemoveQuery>,
) -> ApiResult<StatusCode> {
    user.require_admin()?;
    validate_container_id(&id)?;
    let options = RemoveContainerOptionsBuilder::default()
        .force(query.force)
        .v(query.volumes)
        .build();
    state.docker()?.remove_container(&id, Some(options)).await?;
    db::audit(&state.db, Some(&user.username), "container.remove", Some(&id), None).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct LogsQuery {
    tail: Option<String>,
    #[serde(default)]
    timestamps: bool,
}

/// `GET /api/docker/containers/{id}/logs` (WebSocket) — follows the log.
/// Frames: `{"stream":"stdout"|"stderr","text":"..."}`.
pub async fn logs(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<LogsQuery>,
    upgrade: WebSocketUpgrade,
) -> ApiResult<Response> {
    user.require_admin()?;
    validate_container_id(&id)?;
    let tail = match query.tail.as_deref() {
        None => "300".to_owned(),
        Some("all") => "all".to_owned(),
        Some(n) => n
            .parse::<u32>()
            .map(|n| n.min(10_000).to_string())
            .map_err(|_| AppError::BadRequest("tail must be a number or \"all\"".into()))?,
    };
    let docker = state.docker()?.clone();
    Ok(upgrade.on_upgrade(move |socket| stream_logs(socket, docker, id, tail, query.timestamps)))
}

async fn stream_logs(socket: WebSocket, docker: Docker, id: String, tail: String, timestamps: bool) {
    let (mut sink, mut incoming) = socket.split();
    let options = LogsOptionsBuilder::default()
        .follow(true)
        .stdout(true)
        .stderr(true)
        .timestamps(timestamps)
        .tail(&tail)
        .build();
    let mut logs = docker.logs(&id, Some(options));

    loop {
        tokio::select! {
            item = logs.next() => {
                let frame = match item {
                    Some(Ok(output)) => {
                        let stream = match &output {
                            LogOutput::StdErr { .. } => "stderr",
                            _ => "stdout",
                        };
                        json!({ "stream": stream, "text": String::from_utf8_lossy(&output.into_bytes()) })
                    }
                    Some(Err(err)) => json!({ "error": AppError::from(err).to_string() }),
                    None => json!({ "end": true }),
                };
                let finished = frame.get("text").is_none();
                if sink.send(Message::Text(frame.to_string().into())).await.is_err() || finished {
                    break;
                }
            }
            message = incoming.next() => {
                if !matches!(message, Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Text(_) | Message::Binary(_)))) {
                    break;
                }
            }
        }
    }
    let _ = sink.close().await;
    // Let the close handshake finish so the last frames are not lost.
    let _ = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while let Some(Ok(_)) = incoming.next().await {}
    })
    .await;
}

/// `GET /api/docker/images`
pub async fn images(_user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Vec<ImageInfo>>> {
    let options = ListImagesOptionsBuilder::default().all(false).build();
    let mut images: Vec<ImageInfo> = state
        .docker()?
        .list_images(Some(options))
        .await?
        .into_iter()
        .map(|i| ImageInfo {
            id: i.id,
            tags: i.repo_tags.into_iter().filter(|t| t != "<none>:<none>").collect(),
            size: i.size,
            created: i.created,
            containers: i.containers,
        })
        .collect();
    images.sort_by_key(|i| std::cmp::Reverse(i.created));
    Ok(Json(images))
}

/// `DELETE /api/docker/images/{id}?force=`
pub async fn remove_image(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RemoveQuery>,
) -> ApiResult<StatusCode> {
    user.require_admin()?;
    if !valid_image_reference(&id) {
        return Err(AppError::BadRequest("invalid image reference".into()));
    }
    let options = RemoveImageOptionsBuilder::default().force(query.force).build();
    state.docker()?.remove_image(&id, Some(options), None).await?;
    db::audit(&state.db, Some(&user.username), "image.remove", Some(&id), None).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct PullQuery {
    image: String,
}

/// `GET /api/docker/images/pull?image=` (WebSocket) — streams pull progress.
/// Frames: `{"id","status","current","total"}`, then `{"done":true}` or `{"error"}`.
pub async fn pull(
    user: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<PullQuery>,
    upgrade: WebSocketUpgrade,
) -> ApiResult<Response> {
    user.require_admin()?;
    let reference = query.image.trim().to_owned();
    if !valid_image_reference(&reference) {
        return Err(AppError::BadRequest("invalid image reference".into()));
    }
    let docker = state.docker()?.clone();
    db::audit(&state.db, Some(&user.username), "image.pull", Some(&reference), None).await;
    Ok(upgrade.on_upgrade(move |socket| stream_pull(socket, docker, reference)))
}

async fn stream_pull(mut socket: WebSocket, docker: Docker, reference: String) {
    let (image, tag) = split_image_reference(&reference);
    let mut builder = CreateImageOptionsBuilder::default().from_image(&image);
    if !tag.is_empty() {
        builder = builder.tag(&tag);
    }
    let mut progress = docker.create_image(Some(builder.build()), None, None);

    let mut outcome = json!({ "done": true });
    while let Some(item) = progress.next().await {
        let frame = match item {
            Ok(info) => {
                if let Some(detail) = info.error_detail.and_then(|d| d.message) {
                    outcome = json!({ "error": detail });
                    break;
                }
                let detail = info.progress_detail.unwrap_or_default();
                json!({
                    "id": info.id,
                    "status": info.status,
                    "current": detail.current,
                    "total": detail.total,
                })
            }
            Err(err) => {
                outcome = json!({ "error": AppError::from(err).to_string() });
                break;
            }
        };
        if socket.send(Message::Text(frame.to_string().into())).await.is_err() {
            return;
        }
    }
    let _ = socket.send(Message::Text(outcome.to_string().into())).await;
    super::close_gracefully(socket).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_references() {
        assert_eq!(split_image_reference("nginx"), ("nginx".into(), "latest".into()));
        assert_eq!(split_image_reference("nginx:1.27"), ("nginx".into(), "1.27".into()));
        assert_eq!(
            split_image_reference("ghcr.io/immich-app/immich-server:v1.122"),
            ("ghcr.io/immich-app/immich-server".into(), "v1.122".into())
        );
        assert_eq!(
            split_image_reference("localhost:5000/app"),
            ("localhost:5000/app".into(), "latest".into())
        );
        assert_eq!(split_image_reference("alpine@sha256:abc").1, "");
        assert!(valid_image_reference("lscr.io/linuxserver/jellyfin:latest"));
        assert!(!valid_image_reference("nginx; rm -rf /"));
    }
}
