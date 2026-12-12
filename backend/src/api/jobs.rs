//! `/api/jobs` — history and live output of long-running operations.

use axum::{
    Json,
    extract::{Path, Query, State, WebSocketUpgrade, ws::Message},
    response::Response,
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};

use crate::{
    auth::AuthUser,
    error::{ApiResult, AppError},
    jobs::{Job, LogLine},
    state::AppState,
};

#[derive(Deserialize, utoipa::IntoParams)]
pub struct ListQuery {
    /// Most recent first; at most 300.
    #[serde(default = "default_limit")]
    limit: i64,
}

fn default_limit() -> i64 {
    50
}

/// Recent jobs, newest first.
#[utoipa::path(get, path = "/api/v1/jobs", tag = "jobs", params(ListQuery),
    responses((status = 200, body = [Job]), (status = 401, description = "not signed in")))]
pub async fn list(user: AuthUser, State(state): State<AppState>, Query(q): Query<ListQuery>) -> ApiResult<Json<Vec<Job>>> {
    user.require_admin()?;
    Ok(Json(state.jobs.list(q.limit).await?))
}

#[derive(Deserialize, utoipa::IntoParams)]
pub struct LogQuery {
    /// Only lines with a larger sequence number.
    #[serde(default)]
    after: i64,
    #[serde(default = "default_log_limit")]
    limit: i64,
}

fn default_log_limit() -> i64 {
    2000
}

#[derive(Serialize, utoipa::ToSchema)]
pub struct JobDetail {
    job: Job,
    log: Vec<LogLine>,
}

/// One job with (a page of) its output.
#[utoipa::path(get, path = "/api/v1/jobs/{id}", tag = "jobs", params(("id" = String, Path), LogQuery),
    responses((status = 200, body = JobDetail), (status = 404, description = "no such job")))]
pub async fn get(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<LogQuery>,
) -> ApiResult<Json<JobDetail>> {
    user.require_admin()?;
    let job = state.jobs.get(&id).await?.ok_or(AppError::NotFound)?;
    let log = state.jobs.log(&id, q.after, q.limit).await?;
    Ok(Json(JobDetail { job, log }))
}

/// Cancel a running background job.
#[utoipa::path(post, path = "/api/v1/jobs/{id}/cancel", tag = "jobs", params(("id" = String, Path)),
    responses((status = 200, description = "job cancelled"), (status = 404, description = "job not running")))]
pub async fn cancel(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    user.require_admin()?;
    let cancelled = state.jobs.cancel(&id, &user.username).await?;
    if !cancelled {
        return Err(AppError::BadRequest("Job has finished or its worker does not support cancellation".into()));
    }
    crate::db::audit(&state.db, Some(&user.username), "job.cancel_requested", Some(&id), None).await;
    Ok(Json(serde_json::json!({ "cancelRequested": true })))
}

/// `GET /api/jobs/{id}/events` (WebSocket): `job`, the stored lines, live
/// lines, then `done` or `error`.
#[utoipa::path(get, path = "/api/v1/jobs/{id}/events", tag = "jobs", params(("id" = String, Path)),
    responses((status = 101, description = "WebSocket upgrade"), (status = 401, description = "Unauthenticated"), (status = 403, description = "Insufficient permission")))]
pub async fn events(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    upgrade: WebSocketUpgrade,
) -> ApiResult<Response> {
    user.require_admin()?;
    let events = state.jobs.follow(&id).await?.ok_or(AppError::NotFound)?;
    Ok(upgrade.on_upgrade(move |socket| forward(socket, events)))
}

/// Stream job events to a WebSocket until the job ends or the client leaves.
/// Leaving does not stop the job.
pub async fn forward(socket: axum::extract::ws::WebSocket, mut events: tokio::sync::mpsc::Receiver<crate::jobs::JobEvent>) {
    let (mut sink, mut incoming) = socket.split();
    let reader = tokio::spawn(async move { while let Some(Ok(_)) = incoming.next().await {} });
    while let Some(event) = events.recv().await {
        let Ok(text) = serde_json::to_string(&event) else { continue };
        if sink.send(Message::Text(text.into())).await.is_err() {
            break;
        }
    }
    let _ = sink.send(Message::Text(serde_json::json!({ "type": "closed" }).to_string().into())).await;
    super::close_split(sink, reader).await;
}
