//! Feather Time — unified backups (restic), verification, isolated restore drills,
//! transparent Recovery Readiness scoring, and AES-256-GCM encrypted Recovery Bundles (M5).

use std::net::SocketAddr;

use argon2::Argon2;
use axum::{
    Json,
    extract::{ConnectInfo, Path, Query, State, WebSocketUpgrade, ws::Message},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use feather_core::{
    backup::{validate_snapshot_id, validate_source_paths, validate_target},
    protocol::{Event, Op},
};
use rand_core::{OsRng, RngCore};
use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};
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

// ---------------------------------------------------------------------------
// Data models
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BackupDestination {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub target: String,
    pub offsite: bool,
    pub key_id: String,
    pub created_at: i64,
    pub last_verified_at: Option<i64>,
    pub last_verify_ok: Option<bool>,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BackupJob {
    pub id: i64,
    pub name: String,
    pub destination_id: i64,
    pub destination_name: String,
    pub source_paths: Vec<String>,
    pub app_aware: bool,
    pub schedule: String,
    pub keep_daily: i64,
    pub keep_weekly: i64,
    pub keep_monthly: i64,
    pub enabled: bool,
    pub last_run_at: Option<i64>,
    pub last_status: String,
    pub last_summary: Option<String>,
    pub last_bytes: Option<i64>,
    pub last_duration_secs: Option<i64>,
}

#[derive(Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BackupRun {
    pub id: i64,
    pub job_id: Option<i64>,
    pub destination_id: Option<i64>,
    pub kind: String,
    pub status: String,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub bytes_processed: Option<i64>,
    pub snapshot_id: Option<String>,
    pub summary: Option<String>,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReadinessFactor {
    pub id: String,
    pub label: String,
    pub points: u8,
    pub max_points: u8,
    pub ok: bool,
    pub detail: String,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryReadiness {
    pub score: u8,
    pub disclaimer: String,
    pub factors: Vec<ReadinessFactor>,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DayBucket {
    pub day_offset: i64,
    /// `"success"`, `"partial"`, `"failed"`, or `"none"`
    pub status: String,
}

#[derive(Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BackupsOverview {
    pub last_backup_at: Option<i64>,
    pub last_verified_restore_at: Option<i64>,
    pub readiness: RecoveryReadiness,
    pub destinations: Vec<BackupDestination>,
    pub jobs: Vec<BackupJob>,
    pub recent_runs: Vec<BackupRun>,
    pub daily_history: Vec<DayBucket>,
}

// ---------------------------------------------------------------------------
// Overview & Readiness calculation
// ---------------------------------------------------------------------------

#[utoipa::path(get, path = "/api/v1/backups/overview", tag = "backups",
    responses((status = 200, body = BackupsOverview), (status = 401, description = "Unauthenticated"), (status = 403, description = "Insufficient permission")))]
pub async fn overview(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<BackupsOverview>> {
    user.require_admin()?;

    let destinations: Vec<BackupDestination> = sqlx::query_as(
        "SELECT id, name, kind, target, offsite != 0 AS offsite, key_id, created_at,
                last_verified_at, CASE WHEN last_verify_ok IS NULL THEN NULL ELSE last_verify_ok != 0 END AS last_verify_ok
         FROM backup_destinations ORDER BY id ASC",
    )
    .fetch_all(&state.db)
    .await?;

    type JobRow = (
        i64, String, i64, String, String, i64, String, i64, i64, i64, i64,
        Option<i64>, String, Option<String>, Option<i64>, Option<i64>,
    );
    let job_rows: Vec<JobRow> = sqlx::query_as(
        "SELECT j.id, j.name, j.destination_id, d.name, j.source_paths, j.app_aware, j.schedule,
                j.keep_daily, j.keep_weekly, j.keep_monthly, j.enabled,
                j.last_run_at, j.last_status, j.last_summary, j.last_bytes, j.last_duration_secs
         FROM backup_jobs j JOIN backup_destinations d ON d.id = j.destination_id
         ORDER BY j.id ASC",
    )
    .fetch_all(&state.db)
    .await?;

    let jobs: Vec<BackupJob> = job_rows
        .into_iter()
        .map(
            |(
                id, name, destination_id, destination_name, paths_json, app_aware, schedule,
                keep_daily, keep_weekly, keep_monthly, enabled, last_run_at, last_status,
                last_summary, last_bytes, last_duration_secs,
            )| BackupJob {
                id,
                name,
                destination_id,
                destination_name,
                source_paths: serde_json::from_str(&paths_json).unwrap_or_default(),
                app_aware: app_aware != 0,
                schedule,
                keep_daily,
                keep_weekly,
                keep_monthly,
                enabled: enabled != 0,
                last_run_at,
                last_status,
                last_summary,
                last_bytes,
                last_duration_secs,
            },
        )
        .collect();

    let recent_runs: Vec<BackupRun> = sqlx::query_as(
        "SELECT id, job_id, destination_id, kind, status, started_at, finished_at, bytes_processed, snapshot_id, summary
         FROM backup_runs ORDER BY started_at DESC LIMIT 40",
    )
    .fetch_all(&state.db)
    .await?;

    let bundle_exported_at: Option<i64> =
        sqlx::query_as::<_, (String,)>("SELECT value FROM settings WHERE key = 'recovery_bundle_exported_at'")
            .fetch_optional(&state.db)
            .await?
            .and_then(|(v,)| v.parse().ok());

    let now = db::now();
    let window = protection_window(&state.db, now).await?;
    let readiness = compute_readiness(&destinations, &jobs, &window, bundle_exported_at, now);
    let daily_history = build_30_day_history(&window, now);

    let (last_backup_at,last_verified_restore_at) = protection_times(&state.db).await?;
    Ok(Json(BackupsOverview {
        last_backup_at,last_verified_restore_at,
        readiness,
        destinations,
        jobs,
        recent_runs,
        daily_history,
    }))
}

async fn protection_window(pool: &sqlx::SqlitePool, now: i64) -> Result<Vec<BackupRun>, sqlx::Error> {
    sqlx::query_as("SELECT id, job_id, destination_id, kind, status, started_at, finished_at,
        bytes_processed, snapshot_id, NULL AS summary FROM backup_runs
        WHERE (kind='backup' AND (started_at >= ? OR finished_at >= ?))
           OR (kind='drill' AND finished_at >= ? AND verified_paths IS NOT NULL)")
        .bind(now - 30*86400).bind(now - 7*86400).bind(now - 35*86400).fetch_all(pool).await
}

pub(crate) async fn protection_times(pool:&sqlx::SqlitePool) -> Result<(Option<i64>,Option<i64>),sqlx::Error> {
    sqlx::query_as("SELECT MAX(CASE WHEN kind='backup' THEN finished_at END),
                MAX(CASE WHEN kind='drill' AND verified_paths IS NOT NULL THEN finished_at END)
         FROM backup_runs WHERE status='success'").fetch_one(pool).await
}

fn compute_readiness(
    dests: &[BackupDestination],
    jobs: &[BackupJob],
    runs: &[BackupRun],
    bundle_exported_at: Option<i64>,
    now: i64,
) -> RecoveryReadiness {
    let has_job = jobs.iter().any(|j| j.enabled);
    let fresh = |r: &BackupRun| r.kind == "backup" && r.status == "success" && r.snapshot_id.is_some()
        && r.finished_at.is_some_and(|t| (0..7 * 86_400).contains(&(now - t)));
    let fresh_backup = runs.iter().any(fresh);
    let has_offsite = runs.iter().filter(|r| fresh(r)).any(|r| dests.iter().any(|d| d.offsite && Some(d.id) == r.destination_id));
    let verified = dests
        .iter()
        .any(|d| d.last_verify_ok == Some(true) && d.last_verified_at.is_some_and(|t| now - t < 35 * 86_400));
    let drill_ok = runs
        .iter()
        .any(|r| r.kind == "drill" && r.status == "success" && r.snapshot_id.is_some() && r.finished_at.is_some_and(|t| (0..35 * 86_400).contains(&(now-t))));
    let has_bundle = bundle_exported_at.is_some();

    let factors = vec![
        ReadinessFactor {
            id: "jobs".into(),
            label: "Active backup job configured".into(),
            points: if has_job { 20 } else { 0 },
            max_points: 20,
            ok: has_job,
            detail: if has_job { format!("{} job(s) enabled", jobs.iter().filter(|j| j.enabled).count()) } else { "Add a backup job to protect /DATA and apps".into() },
        },
        ReadinessFactor {
            id: "fresh".into(),
            label: "Recent successful backup (< 7 days)".into(),
            points: if fresh_backup { 20 } else { 0 },
            max_points: 20,
            ok: fresh_backup,
            detail: if fresh_backup { "Completed within the last 7 days".into() } else { "No successful backup in the past 7 days".into() },
        },
        ReadinessFactor {
            id: "offsite".into(),
            label: "Off-site or independent destination (3-2-1)".into(),
            points: if has_offsite { 20 } else { 0 },
            max_points: 20,
            ok: has_offsite,
            detail: if has_offsite { "At least one S3 / SFTP / remote Feather target configured".into() } else { "Add a remote or external USB destination".into() },
        },
        ReadinessFactor {
            id: "verify".into(),
            label: "Repository integrity verified".into(),
            points: if verified { 15 } else { 0 },
            max_points: 15,
            ok: verified,
            detail: if verified { "restic check passed within 35 days".into() } else { "Run Verify on a backup destination".into() },
        },
        ReadinessFactor {
            id: "drill".into(),
            label: "Isolated restore drill passed".into(),
            points: if drill_ok { 15 } else { 0 },
            max_points: 15,
            ok: drill_ok,
            detail: if drill_ok { "Test restore succeeded within 35 days".into() } else { "Run a Restore Drill to test actual recovery".into() },
        },
        ReadinessFactor {
            id: "bundle".into(),
            label: "Encrypted Recovery Bundle exported".into(),
            points: if has_bundle { 10 } else { 0 },
            max_points: 10,
            ok: has_bundle,
            detail: if has_bundle { "Portable config bundle exported".into() } else { "Export a Recovery Bundle for hardware replacement".into() },
        },
    ];
    let score: u8 = factors.iter().map(|f| f.points).sum();
    RecoveryReadiness {
        score,
        disclaimer: "Readiness measures configured protection checks — it is not a guarantee against data loss.".into(),
        factors,
    }
}

fn build_30_day_history(runs: &[BackupRun], now: i64) -> Vec<DayBucket> {
    let mut out = Vec::with_capacity(30);
    for days_ago in (0..30).rev() {
        let end = now - days_ago * 86_400;
        let start = end - 86_400;
        let day_runs: Vec<&BackupRun> = runs
            .iter()
            .filter(|r| r.kind == "backup" && r.started_at >= start && r.started_at < end)
            .collect();
        let status = if day_runs.is_empty() {
            "none"
        } else if day_runs.iter().any(|r| r.status == "failed") {
            "failed"
        } else if day_runs.iter().any(|r| r.status != "success" || r.finished_at.is_none()) {
            "partial"
        } else {
            "success"
        };
        out.push(DayBucket { day_offset: days_ago, status: status.into() });
    }
    out
}

// ---------------------------------------------------------------------------
// Destinations CRUD
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateDestinationBody {
    name: String,
    kind: String,
    target: String,
    passphrase: String,
    #[serde(default)]
    offsite: bool,
}

pub async fn create_destination(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(body): Json<CreateDestinationBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let name = body.name.trim().to_owned();
    if name.is_empty() || name.len() > 64 {
        return Err(AppError::BadRequest("destination name must be 1–64 characters".into()));
    }
    validate_target(&body.kind, &body.target)?;
    if body.passphrase.len() < 8 {
        return Err(AppError::BadRequest("repository passphrase must be at least 8 characters".into()));
    }

    let mut id_bytes = [0u8; 8];
    OsRng.fill_bytes(&mut id_bytes);
    let key_id = format!("dest_{}", hex::encode(id_bytes));
    let offsite = body.offsite || matches!(body.kind.as_str(), "s3" | "sftp" | "feather");

    let mut init_warning = None;
    match sys::agent()?
        .action(Op::BackupInit {
            key_id: key_id.clone(),
            kind: body.kind.clone(),
            target: body.target.trim().to_owned(),
            password: body.passphrase,
        })
        .await
    {
        Ok(_) => {}
        Err(err) if err.kind == feather_core::ErrorKind::Unavailable => {
            init_warning = Some(err.message);
        }
        Err(err) => return Err(err.into()),
    }

    let res = sqlx::query(
        "INSERT INTO backup_destinations (name, kind, target, offsite, key_id, created_at)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&name)
    .bind(&body.kind)
    .bind(body.target.trim())
    .bind(i64::from(offsite))
    .bind(&key_id)
    .bind(db::now())
    .execute(&state.db)
    .await
    .map_err(|_| AppError::Conflict(format!("destination `{name}` already exists")))?;

    db::audit(&state.db, Some(&user.username), "backup.destination_added", Some(&name), Some(addr.ip())).await;
    Ok(Json(json!({ "id": res.last_insert_rowid(), "keyId": key_id, "warning": init_warning })))
}

pub async fn delete_destination(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let res = sqlx::query("DELETE FROM backup_destinations WHERE id = ?")
        .bind(id)
        .execute(&state.db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    db::audit(&state.db, Some(&user.username), "backup.destination_deleted", Some(&id.to_string()), Some(addr.ip())).await;
    Ok(Json(json!({ "deleted": true })))
}

// ---------------------------------------------------------------------------
// Backup Jobs CRUD
// ---------------------------------------------------------------------------

#[derive(Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateJobBody {
    name: String,
    destination_id: i64,
    source_paths: Vec<String>,
    #[serde(default = "default_true")]
    app_aware: bool,
    #[serde(default = "default_daily")]
    schedule: String,
    #[serde(default = "default_7")]
    keep_daily: i64,
    #[serde(default = "default_4")]
    keep_weekly: i64,
    #[serde(default = "default_6")]
    keep_monthly: i64,
}
fn default_true() -> bool { true }
fn default_daily() -> String { "daily".into() }
fn default_7() -> i64 { 7 }
fn default_4() -> i64 { 4 }
fn default_6() -> i64 { 6 }

#[utoipa::path(post, path = "/api/v1/backups/jobs", tag = "backups", request_body = CreateJobBody,
    responses((status = 200, body = Object), (status = 401, description = "Unauthenticated"), (status = 403, description = "Insufficient permission")))]
pub async fn create_job(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(body): Json<CreateJobBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let name = body.name.trim().to_owned();
    if name.is_empty() || name.len() > 64 {
        return Err(AppError::BadRequest("job name must be 1–64 characters".into()));
    }
    if !matches!(body.schedule.as_str(), "manual" | "hourly" | "daily" | "weekly" | "monthly") {
        return Err(AppError::BadRequest("invalid schedule".into()));
    }
    validate_source_paths(&body.source_paths)?;
    let paths_json = serde_json::to_string(&body.source_paths).map_err(|e| AppError::Internal(e.into()))?;

    let res = sqlx::query(
        "INSERT INTO backup_jobs (name, destination_id, source_paths, app_aware, schedule, keep_daily, keep_weekly, keep_monthly)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&name)
    .bind(body.destination_id)
    .bind(&paths_json)
    .bind(i64::from(body.app_aware))
    .bind(&body.schedule)
    .bind(body.keep_daily.clamp(1, 365))
    .bind(body.keep_weekly.clamp(0, 104))
    .bind(body.keep_monthly.clamp(0, 120))
    .execute(&state.db)
    .await
    .map_err(|_| AppError::Conflict(format!("backup job `{name}` already exists or destination missing")))?;

    db::audit(&state.db, Some(&user.username), "backup.job_created", Some(&name), Some(addr.ip())).await;
    Ok(Json(json!({ "id": res.last_insert_rowid() })))
}

#[derive(Deserialize)]
pub struct ToggleJobBody {
    enabled: bool,
}

pub async fn toggle_job(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
    Json(body): Json<ToggleJobBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let res = sqlx::query("UPDATE backup_jobs SET enabled = ? WHERE id = ?")
        .bind(i64::from(body.enabled))
        .bind(id)
        .execute(&state.db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete_job(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let res = sqlx::query("DELETE FROM backup_jobs WHERE id = ?")
        .bind(id)
        .execute(&state.db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    db::audit(&state.db, Some(&user.username), "backup.job_deleted", Some(&id.to_string()), Some(addr.ip())).await;
    Ok(Json(json!({ "deleted": true })))
}

// ---------------------------------------------------------------------------
// Live Job Execution: Run Backup / Verify / Restore Drill / Snapshots
// ---------------------------------------------------------------------------

#[utoipa::path(get, path = "/api/v1/backups/jobs/{id}/run", tag = "backups", params(("id" = i64, Path)),
    responses((status = 101, description = "WebSocket upgrade"), (status = 401, description = "Unauthenticated"), (status = 403, description = "Insufficient permission")))]
pub async fn run_job(
    user: AuthUser,
    State(state): State<AppState>,
    Path(job_id): Path<i64>,
    upgrade: WebSocketUpgrade,
) -> ApiResult<Response> {
    user.require_admin()?;
    Ok(upgrade.on_upgrade(move |mut socket| async move {
        match start_backup(&state, job_id, &user.username, false).await {
            Ok(id) => if let Ok(Some(rx)) = state.jobs.follow(&id).await { super::jobs::forward(socket, rx).await },
            Err(e) => {
                let _ = socket.send(Message::Text(json!({"type":"error","message":e.to_string()}).to_string().into())).await;
                super::close_gracefully(socket).await;
            }
        }
    }))
}

pub(crate) async fn start_backup(state: &AppState, job_id: i64, username: &str, scheduled: bool) -> ApiResult<String> {
    type Row = (String, i64, String, String, String, String, i64, i64, i64, bool);
    let row: Option<Row> = sqlx::query_as(
        "SELECT j.name, j.destination_id, d.key_id, d.kind, d.target, j.source_paths,
                j.keep_daily, j.keep_weekly, j.keep_monthly, j.app_aware
         FROM backup_jobs j JOIN backup_destinations d ON d.id = j.destination_id WHERE j.id = ?",
    )
    .bind(job_id)
    .fetch_optional(&state.db)
    .await?;
    let Some((job_name, dest_id, key_id, kind, target, paths_json, kd, kw, km, app_aware)) = row else {
        return Err(AppError::NotFound);
    };
    let guard = state.lock_stack(&format!("__backup_dest_{dest_id}"))?;
    let sources: Vec<String> = serde_json::from_str(&paths_json).map_err(|e| AppError::Internal(e.into()))?;
    let now = db::now();
    let claimed = sqlx::query("UPDATE backup_jobs SET last_started_at=?, last_status='running'
        WHERE id=? AND (?=0 OR (enabled=1 AND MAX(COALESCE(last_started_at,0),COALESCE(last_run_at,0)) <= ? -
          CASE schedule WHEN 'hourly' THEN 3600 WHEN 'daily' THEN 86400 WHEN 'weekly' THEN 604800
                        WHEN 'monthly' THEN 2592000 ELSE 9223372036854775807 END))")
        .bind(now).bind(job_id).bind(scheduled).bind(now).execute(&state.db).await?;
    if claimed.rows_affected() == 0 { return Err(AppError::Conflict("backup is no longer due".into())); }
    db::audit(&state.db, Some(username), "backup.run", Some(&job_name), None).await;

    let op = Op::BackupRun {
        key_id,
        kind,
        target,
        sources,
        app_aware,
        keep_daily: kd as u32,
        keep_weekly: kw as u32,
        keep_monthly: km as u32,
    };
    let (events, ready) = run_agent_backup(state.clone(), op, Some(job_id), Some(dest_id), "backup", guard);
    let started = state.jobs.start("backup.run", &format!("Backup: {job_name}"), None, Some(username), events).await;
    if started.is_ok() {
        let _ = ready.send(());
    } else {
        sqlx::query("UPDATE backup_jobs SET last_status='failed',last_summary='Job registration failed' WHERE id=? AND last_started_at=?")
            .bind(job_id).bind(now).execute(&state.db).await?;
    }
    started
}

/// An evacuation credits only its actual paths. It cannot advance a larger
/// scheduled job or prune the last good snapshots while a disk is failing.
pub(crate) async fn evacuate(state:&AppState, destination:i64, sources:Vec<String>) -> ApiResult<String> {
    let guard=state.lock_stack(&format!("__backup_dest_{destination}"))?;
    let (key_id,kind,target):(String,String,String)=sqlx::query_as(
        "SELECT key_id,kind,target FROM backup_destinations WHERE id=? AND kind IN ('local','usb')")
        .bind(destination).fetch_one(&state.db).await?;
    let op=Op::BackupRun{key_id,kind,target,sources,app_aware:true,keep_daily:0,keep_weekly:0,keep_monthly:0};
    let (events,ready)=run_agent_backup(state.clone(),op,None,Some(destination),"backup",guard);
    let id=state.jobs.start("backup.evacuate","Disk evacuation",None,Some("feather"),events).await?;
    let _=ready.send(());
    Ok(id)
}

pub async fn verify_destination(
    user: AuthUser,
    State(state): State<AppState>,
    Path(dest_id): Path<i64>,
    upgrade: WebSocketUpgrade,
) -> ApiResult<Response> {
    user.require_admin()?;
    let row: Option<(String, String, String, String)> =
        sqlx::query_as("SELECT name, key_id, kind, target FROM backup_destinations WHERE id = ?")
            .bind(dest_id)
            .fetch_optional(&state.db)
            .await?;
    let Some((name, key_id, kind, target)) = row else {
        return Err(AppError::NotFound);
    };
    db::audit(&state.db, Some(&user.username), "backup.verify", Some(&name), None).await;

    let op = Op::BackupVerify { key_id, kind, target, subset_percent: 5 };
    Ok(stream_backup_op(
        upgrade,
        state,
        user.username,
        format!("__backup_dest_{dest_id}"),
        "backup.verify",
        format!("Verify: {name}"),
        None,
        Some(dest_id),
        "verify",
        op,
    ))
}

async fn claim_drill(pool: &sqlx::SqlitePool, id: i64, now: i64) -> Result<Option<i64>, sqlx::Error> {
    // On failure retry at most daily. Successful drills reset the monthly interval.
    sqlx::query_scalar("UPDATE backup_destinations SET drill_claimed_at=?, drill_cursor=drill_cursor+1
        WHERE id=? AND COALESCE(drill_claimed_at,0)<=?-86400
        AND NOT EXISTS(SELECT 1 FROM backup_runs WHERE destination_id=? AND kind='drill'
          AND status='success' AND verified_paths IS NOT NULL AND finished_at > ?-2592000)
        RETURNING drill_cursor-1")
        .bind(now).bind(id).bind(now).bind(id).bind(now).fetch_optional(pool).await
}

pub(crate) async fn schedule_drills(state: &AppState, now: i64) -> Result<(), sqlx::Error> {
    type Candidate = (i64,String,String,String,String,String);
    let rows: Vec<Candidate> = sqlx::query_as("SELECT d.id,d.name,d.key_id,d.kind,d.target,r.snapshot_id
        FROM backup_destinations d JOIN backup_runs r ON r.id=(
            SELECT id FROM backup_runs WHERE destination_id=d.id AND kind='backup' AND retained=1
              AND status='success' AND snapshot_id IS NOT NULL ORDER BY finished_at DESC,id DESC LIMIT 1)
        WHERE COALESCE(d.drill_claimed_at,0)<=?-86400 ORDER BY d.drill_claimed_at")
        .bind(now).fetch_all(&state.db).await?;
    for (id,name,key_id,kind,target,snapshot_id) in rows {
        let Ok(guard) = state.lock_stack(&format!("__backup_dest_{id}")) else { continue };
        let Some(cursor) = claim_drill(&state.db,id,now).await? else { continue };
        let op = Op::BackupRestore { key_id,kind,target,snapshot_id,target_dir:String::new(),
            is_drill:true,cursor:Some(cursor as u64) };
        let (events, ready) = run_agent_backup(state.clone(),op,None,Some(id),"drill",guard);
        if let Err(err) = state.jobs.start("backup.drill",&format!("Restore drill: {name}"),
            None,Some("scheduler"),events).await {
            tracing::warn!(%err,"could not record scheduled restore drill");
        } else { let _ = ready.send(()); }
        break;
    }
    Ok(())
}

pub async fn drill_destination(
    user: AuthUser,
    State(state): State<AppState>,
    Path(dest_id): Path<i64>,
    upgrade: WebSocketUpgrade,
) -> ApiResult<Response> {
    user.require_admin()?;
    let row: Option<(String, String, String, String)> =
        sqlx::query_as("SELECT name, key_id, kind, target FROM backup_destinations WHERE id = ?")
            .bind(dest_id)
            .fetch_optional(&state.db)
            .await?;
    let Some((name, key_id, kind, target)) = row else {
        return Err(AppError::NotFound);
    };
    db::audit(&state.db, Some(&user.username), "backup.restore_drill", Some(&name), None).await;

    let op = Op::BackupRestore {
        key_id,
        kind,
        target,
        snapshot_id: "latest".into(),
        target_dir: String::new(),
        is_drill: true,
        cursor: None,
    };
    Ok(stream_backup_op(
        upgrade,
        state,
        user.username,
        format!("__backup_dest_{dest_id}"),
        "backup.drill",
        format!("Restore drill: {name}"),
        None,
        Some(dest_id),
        "drill",
        op,
    ))
}

pub async fn list_snapshots(
    State(state): State<AppState>,
    user: AuthUser,
    Path(dest_id): Path<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let row: Option<(String, String, String)> =
        sqlx::query_as("SELECT key_id, kind, target FROM backup_destinations WHERE id = ?")
            .bind(dest_id)
            .fetch_optional(&state.db)
            .await?;
    let Some((key_id, kind, target)) = row else {
        return Err(AppError::NotFound);
    };
    let val = sys::agent()?.action(Op::BackupSnapshots { key_id, kind, target }).await?;
    Ok(Json(val))
}

#[derive(Deserialize)]
pub struct RestoreQuery {
    snapshot: String,
    target: String,
}

pub async fn restore_snapshot(
    user: AuthUser,
    State(state): State<AppState>,
    Path(dest_id): Path<i64>,
    Query(q): Query<RestoreQuery>,
    upgrade: WebSocketUpgrade,
) -> ApiResult<Response> {
    user.require_admin()?;
    validate_snapshot_id(&q.snapshot)?;
    validate_source_paths(std::slice::from_ref(&q.target))?;
    let row: Option<(String, String, String, String)> =
        sqlx::query_as("SELECT name, key_id, kind, target FROM backup_destinations WHERE id = ?")
            .bind(dest_id)
            .fetch_optional(&state.db)
            .await?;
    let Some((name, key_id, kind, target)) = row else {
        return Err(AppError::NotFound);
    };
    db::audit(&state.db, Some(&user.username), "backup.restore", Some(&format!("{name}@{}", q.snapshot)), None).await;

    let op = Op::BackupRestore {
        key_id,
        kind,
        target,
        snapshot_id: q.snapshot,
        target_dir: q.target,
        is_drill: false,
        cursor: None,
    };
    Ok(stream_backup_op(
        upgrade,
        state,
        user.username,
        format!("__backup_dest_{dest_id}"),
        "backup.restore",
        format!("Restore: {name}"),
        None,
        Some(dest_id),
        "restore",
        op,
    ))
}

#[allow(clippy::too_many_arguments)]
fn stream_backup_op(
    upgrade: WebSocketUpgrade,
    state: AppState,
    username: String,
    lock_key: String,
    job_kind: &'static str,
    title: String,
    job_id: Option<i64>,
    dest_id: Option<i64>,
    run_kind: &'static str,
    op: Op,
) -> Response {
    upgrade.on_upgrade(move |mut socket| async move {
        let started = match state.lock_stack(&lock_key) {
            Ok(guard) => {
                let (events, ready) = run_agent_backup(state.clone(), op, job_id, dest_id, run_kind, guard);
                match state.jobs.start(job_kind, &title, None, Some(&username), events).await {
                    Ok(id) => { let _ = ready.send(()); state.jobs.follow(&id).await.map_err(|e| e.to_string()) },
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
    })
}

fn run_agent_backup(
    state: AppState,
    op: Op,
    job_id: Option<i64>,
    dest_id: Option<i64>,
    run_kind: &'static str,
    guard: StackGuard,
) -> (mpsc::Receiver<RunEvent>, tokio::sync::oneshot::Sender<()>) {
    let (ready, registered) = tokio::sync::oneshot::channel();
    let (tx, rx) = mpsc::channel(256);
    tokio::spawn(async move {
        let _guard = guard;
        if registered.await.is_err() { return; }
        let started_at = db::now();
        let run_insert = sqlx::query(
            "INSERT INTO backup_runs (job_id, destination_id, kind, status, started_at) VALUES (?, ?, ?, 'running', ?)",
        )
        .bind(job_id)
        .bind(dest_id)
        .bind(run_kind)
        .bind(started_at)
        .execute(&state.db)
        .await;
        let run_id = match run_insert {
            Ok(row) => row.last_insert_rowid(),
            Err(err) => { let _ = tx.send(RunEvent::Error {message: err.to_string()}).await; return; }
        };

        let mut exit_code = -1;
        let mut err_summary: Option<String> = None;

        let mut evidence = Value::Null;
        let mut op = op;
        let result = async {
            let agent = sys::agent()?;
            if let Op::BackupRestore { ref key_id, ref kind, ref target, ref mut snapshot_id, is_drill:true, .. } = op
                && snapshot_id == "latest" {
                let listing = agent.action(Op::BackupSnapshots {key_id:key_id.clone(),kind:kind.clone(),target:target.clone()}).await?;
                let snapshots: Vec<feather_core::backup::ResticSnapshot> = serde_json::from_value(listing)
                    .map_err(|e| AppError::Internal(e.into()))?;
                let host = state.telemetry.borrow().host.hostname.clone();
                let latest = snapshots.into_iter().filter(|s| s.hostname.as_deref() == Some(host.as_str()))
                    .max_by_key(|s| time::OffsetDateTime::parse(&s.time, &time::format_description::well_known::Rfc3339).ok())
                    .ok_or_else(|| AppError::BadRequest("No local-host snapshot available to drill".into()))?;
                snapshot_id.clone_from(&latest.id);
            }
            Ok::<_, AppError>(agent.call(op).await?)
        }.await;
        match result {
            Ok(mut events) => {
                while let Some(event) = events.recv().await {
                    match event {
                        Event::Line { stream, text } => {
                            let stream = if stream == "stderr" { "stderr" } else { "stdout" };
                            let _ = tx.send(RunEvent::Line { stream, text }).await;
                        }
                        Event::Value { value } => { evidence = value; exit_code = 0; break; }
                        Event::Exit { code } => { exit_code = code; break; }
                        Event::Error { error } => { err_summary = Some(error.message); break; }
                        _ => {}
                    }
                }
            }
            Err(err) => err_summary = Some(err.to_string()),
        }

        let retained = evidence.get_mut("retained").map(Value::take).unwrap_or_default();
        let snapshot = evidence["snapshot"].as_str();
        let repository = evidence["repository"].as_str();
        let bytes = evidence["bytes"].as_i64();
        if matches!(run_kind, "backup" | "drill") && exit_code == 0 &&
            (snapshot.is_none() || repository.is_none() || evidence["paths"].as_array().is_none_or(Vec::is_empty)
                || (run_kind == "backup" && !retained.is_array())
                || (run_kind == "drill" && evidence["full"] != true && !evidence["sha256"].is_string())) {
            exit_code = -1;
            err_summary = Some("Missing snapshot evidence".into());
        }
        let finished_at = db::now();
        let ok = exit_code == 0 && err_summary.is_none();
        let status = if ok { "success" } else { "failed" };
        let summary = err_summary.unwrap_or_else(|| if ok { "Completed".into() } else { format!("Exited with code {exit_code}") });

        let saved = async {
            let mut db = state.db.begin().await?;
            if ok && run_kind == "backup" {
                sqlx::query("UPDATE backup_runs SET retained=0 WHERE repository_id=? AND retained=1
                    AND snapshot_id NOT IN (SELECT value FROM json_each(?))")
                    .bind(repository).bind(retained.to_string()).execute(&mut *db).await?;
            }
            sqlx::query("UPDATE backup_runs SET status=?, finished_at=?, summary=?, snapshot_id=?, verified_paths=?,
                         repository_id=?, evidence=?, retained=?, bytes_processed=? WHERE id=?")
                .bind(status).bind(finished_at).bind(&summary).bind(snapshot)
                .bind((ok && run_kind=="drill").then(|| evidence["paths"].to_string()))
                .bind(repository).bind((ok && !evidence.is_null()).then(|| evidence.to_string()))
                .bind(ok && run_kind=="backup").bind(bytes).bind(run_id).execute(&mut *db).await?;
            if let Some(job_id) = job_id {
                sqlx::query("UPDATE backup_jobs SET last_run_at=?, last_status=?, last_summary=?, last_duration_secs=?, last_bytes=? WHERE id=?")
                    .bind(finished_at).bind(status).bind(&summary).bind(finished_at-started_at).bind(bytes)
                    .bind(job_id).execute(&mut *db).await?;
            }
            if run_kind == "verify" && let Some(dest_id) = dest_id {
                sqlx::query("UPDATE backup_destinations SET last_verified_at=?, last_verify_ok=? WHERE id=?")
                    .bind(finished_at).bind(ok).bind(dest_id).execute(&mut *db).await?;
            }
            db.commit().await
        }.await;
        if let Err(err) = saved {
            tracing::error!(%err, run_id, "could not save backup result");
            let _ = tx.send(RunEvent::Error { message: "Could not save the backup result".into() }).await;
            return;
        }
        let terminal = if ok || exit_code >= 0 { RunEvent::Done {code:exit_code} }
            else { RunEvent::Error { message: summary } };
        let _ = tx.send(terminal).await;
    });
    (rx,ready)
}

// ---------------------------------------------------------------------------
// Portable AES-256-GCM Encrypted Feather Recovery Bundle
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EncryptedRecoveryBundle {
    pub format: String,
    pub version: u32,
    pub kdf: String,
    pub salt_b64: String,
    pub nonce_b64: String,
    pub ciphertext_b64: String,
}

fn derive_bundle_key(passphrase: &str, salt: &[u8]) -> Result<LessSafeKey, String> {
    let mut key_bytes = [0u8; 32];
    Argon2::default()
        .hash_password_into(passphrase.as_bytes(), salt, &mut key_bytes)
        .map_err(|e| format!("KDF failed: {e}"))?;
    let unbound = UnboundKey::new(&aead::AES_256_GCM, &key_bytes).map_err(|_| "invalid key length")?;
    Ok(LessSafeKey::new(unbound))
}

pub fn encrypt_recovery_bundle(payload: &Value, passphrase: &str) -> Result<EncryptedRecoveryBundle, String> {
    if passphrase.len() < 10 {
        return Err("recovery bundle passphrase must be at least 10 characters".into());
    }
    let mut salt = [0u8; 16];
    let mut nonce_bytes = [0u8; 12];
    OsRng.fill_bytes(&mut salt);
    OsRng.fill_bytes(&mut nonce_bytes);

    let key = derive_bundle_key(passphrase, &salt)?;
    let mut plaintext = serde_json::to_vec(payload).map_err(|e| e.to_string())?;
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    key.seal_in_place_append_tag(nonce, Aad::from(b"feather-recovery-bundle-v1"), &mut plaintext)
        .map_err(|_| "encryption failed")?;

    Ok(EncryptedRecoveryBundle {
        format: "feather-recovery-bundle".into(),
        version: 1,
        kdf: "argon2id".into(),
        salt_b64: B64.encode(salt),
        nonce_b64: B64.encode(nonce_bytes),
        ciphertext_b64: B64.encode(plaintext),
    })
}

pub fn decrypt_recovery_bundle(bundle: &EncryptedRecoveryBundle, passphrase: &str) -> Result<Value, String> {
    if bundle.format != "feather-recovery-bundle" || bundle.version != 1 {
        return Err("unsupported recovery bundle format".into());
    }
    let salt = B64.decode(&bundle.salt_b64).map_err(|_| "corrupt salt")?;
    let nonce_vec = B64.decode(&bundle.nonce_b64).map_err(|_| "corrupt nonce")?;
    let nonce_arr: [u8; 12] = nonce_vec.try_into().map_err(|_| "invalid nonce length")?;
    let mut data = B64.decode(&bundle.ciphertext_b64).map_err(|_| "corrupt ciphertext")?;

    let key = derive_bundle_key(passphrase, &salt)?;
    let nonce = Nonce::assume_unique_for_key(nonce_arr);
    let plain = key
        .open_in_place(nonce, Aad::from(b"feather-recovery-bundle-v1"), &mut data)
        .map_err(|_| "wrong passphrase or corrupted recovery bundle")?;
    serde_json::from_slice(plain).map_err(|e| format!("corrupt bundle JSON: {e}"))
}

#[derive(Deserialize)]
pub struct ExportBundleBody {
    passphrase: String,
}

async fn recovery_inventory(pool: &sqlx::SqlitePool, username: &str) -> Result<Value, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let settings: Vec<(String, String)> = sqlx::query_as("SELECT key, value FROM settings
        WHERE key IN ('oobe_dismissed','speed_test','power_profile','firewall_base')")
        .fetch_all(&mut *tx).await?;
    let shares: Vec<(String, String, i64, i64)> = sqlx::query_as("SELECT name,path,smb,nfs FROM shares")
        .fetch_all(&mut *tx).await?;
    let access: Vec<(String,String,i64,i64,String,String)> = sqlx::query_as(
        "SELECT name,comment,read_only,guest,smb_users,nfs_clients FROM shares").fetch_all(&mut *tx).await?;
    let mut destinations: Vec<(String,String,String,i64)> = sqlx::query_as(
        "SELECT name,kind,target,offsite FROM backup_destinations ORDER BY id").fetch_all(&mut *tx).await?;
    for (_, kind, target, _) in &mut destinations {
        if matches!(kind.as_str(), "local" | "usb") {
            continue;
        }
        // Preserve plain sftp:user@host paths. Other userinfo or URL parameters
        // may contain passwords or access tokens that belong in an offline vault.
        let plain_sftp = kind == "sftp" && target.strip_prefix("sftp:")
            .and_then(|t| t.split_once('@')).is_some_and(|(user,host)| {
                !host.contains('@') && user.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
            });
        if target.contains(['?', '#']) || (target.contains('@') && !plain_sftp) {
            *target = "[redacted]".into();
        }
    }
    let keys: Vec<(String,String)> = sqlx::query_as("SELECT name,key_id FROM backup_destinations")
        .fetch_all(&mut *tx).await?;
    type Job = (String,String,String,bool,String,i64,i64,i64,bool);
    let jobs: Vec<Job> = sqlx::query_as(
        "SELECT j.name,d.name,j.source_paths,j.app_aware,j.schedule,j.keep_daily,j.keep_weekly,j.keep_monthly,j.enabled
         FROM backup_jobs j JOIN backup_destinations d ON d.id=j.destination_id").fetch_all(&mut *tx).await?;
    let proxy_routes: Vec<(String,String,String)> = sqlx::query_as("SELECT domain,upstream,tls FROM proxy_routes
        WHERE instr(upstream,'@')=0 AND instr(upstream,'?')=0 AND instr(upstream,'#')=0")
        .fetch_all(&mut *tx).await?;
    let enabled: Vec<(String,bool)> = sqlx::query_as("SELECT domain,enabled FROM proxy_routes")
        .fetch_all(&mut *tx).await?;
    tx.commit().await?;
    Ok(json!({"featherVersion":env!("CARGO_PKG_VERSION"),"exportedAt":db::now(),"exportedBy":username,
        "settings":settings,"shares":shares,"shareAccess":access,"backupDestinations":destinations,
        "repositoryKeys":keys,"backupJobs":jobs,"proxyRoutes":proxy_routes,"proxyEnabled":enabled}))
}

pub async fn export_recovery_bundle(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(body): Json<ExportBundleBody>,
) -> ApiResult<Response> {
    user.require_admin()?;
    let payload = recovery_inventory(&state.db, &user.username).await?;
    let encrypted = encrypt_recovery_bundle(&payload, &body.passphrase).map_err(AppError::BadRequest)?;
    let json_text = serde_json::to_string_pretty(&encrypted).map_err(|e| AppError::Internal(e.into()))?;

    let _ = sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES ('recovery_bundle_exported_at', ?)")
        .bind(db::now().to_string())
        .execute(&state.db)
        .await;
    db::audit(&state.db, Some(&user.username), "backup.recovery_bundle_exported", None, Some(addr.ip())).await;

    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/json; charset=utf-8"),
            (header::CONTENT_DISPOSITION, "attachment; filename=\"feather-recovery-bundle.json\""),
        ],
        json_text,
    )
        .into_response())
}

#[derive(Deserialize)]
pub struct InspectBundleBody {
    bundle: EncryptedRecoveryBundle,
    passphrase: String,
}

pub async fn inspect_recovery_bundle(
    user: AuthUser,
    Json(body): Json<InspectBundleBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let decrypted = decrypt_recovery_bundle(&body.bundle, &body.passphrase).map_err(AppError::BadRequest)?;
    Ok(Json(decrypted))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn monthly_claim_and_full_history_survive_busy_days() {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1)
            .connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::raw_sql("INSERT INTO backup_destinations(name,kind,target,key_id,created_at)
            VALUES ('home','local','/DATA/repo','dest_key',1),
            ('peer','feather','rest:https://user:PRIVATE_FIXTURE@host/repo','peer_key',1),
            ('bucket','s3','s3:https://example.org/b?token=PRIVATE_FIXTURE','bucket_key',1),
            ('remote','sftp','sftp:home@host:/repo','remote_key',1);
            INSERT INTO shares(name,path,read_only,smb_users,created_at)
            VALUES ('photos','/DATA/photos',1,'[]',1);
            INSERT INTO proxy_routes(domain,upstream,tls,created_at)
            VALUES ('home.test','localhost:9000','internal',1);
            INSERT INTO backup_jobs(name,destination_id,source_paths) VALUES ('family',1,'[]')")
            .execute(&db).await.unwrap();
        sqlx::query("INSERT INTO settings(key,value) VALUES('cloud_credentials','PRIVATE_FIXTURE'),('speed_test','1')")
            .execute(&db).await.unwrap();
        let payload = recovery_inventory(&db,"owner").await.unwrap();
        assert!(!payload.to_string().contains("PRIVATE_FIXTURE"));
        assert_eq!(payload["settings"][0][0],"speed_test");
        assert_eq!(payload["shares"][0][1],"/DATA/photos");
        assert_eq!(payload["shareAccess"][0][2],1);
        assert_eq!(payload["proxyRoutes"][0][2],"internal");
        assert!(payload["repositoryKeys"].as_array().unwrap().iter().any(|row| row[1]=="dest_key"));
        assert_eq!(payload["backupDestinations"][1][2],"[redacted]");
        assert_eq!(payload["backupDestinations"][2][2],"[redacted]");
        assert_eq!(payload["backupDestinations"][3][2],"sftp:home@host:/repo");
        assert_eq!(payload["backupJobs"][0][1],"home");
        let now = 100*86400;
        let (first,second) = tokio::join!(claim_drill(&db,1,now),claim_drill(&db,1,now));
        assert_eq!([first.unwrap(),second.unwrap()].into_iter().flatten().collect::<Vec<_>>(),[0]);
        sqlx::raw_sql("INSERT INTO backup_runs(destination_id,kind,status,started_at,finished_at,snapshot_id,verified_paths)
            VALUES (1,'drill','success',8640000,8640000,'abc','[1]');
            INSERT INTO backup_runs(kind,status,started_at,finished_at) VALUES ('backup','failed',8812801,8812802);
            WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<60)
            INSERT INTO backup_runs(kind,status,started_at,finished_at) SELECT 'backup','success',11145500+x,11145500+x FROM n")
            .execute(&db).await.unwrap();
        let later = now+29*86400;
        assert!(claim_drill(&db,1,later).await.unwrap().is_none());
        let runs = protection_window(&db,later).await.unwrap();
        assert_eq!(runs.len(),62);
        assert!(build_30_day_history(&runs,later).iter().any(|day| day.status=="failed"));
        assert!(compute_readiness(&[],&[],&runs,None,later).factors.iter().any(|f| f.id=="drill" && f.ok));
        assert_eq!(claim_drill(&db,1,now+30*86400).await.unwrap(),Some(1));
        assert!(!protection_window(&db,now+36*86400).await.unwrap().iter().any(|r| r.kind=="drill"));
    }

    #[test]
    fn unfinished_backup_is_not_a_success() {
        let mut run = BackupRun {
            id: 1, job_id: None, destination_id: None, kind: "backup".into(),
            status: "running".into(), started_at: 100, finished_at: None,
            bytes_processed: None, snapshot_id: None, summary: None,
        };
        for (status, end, expected) in [
            ("running", None, "partial"), ("partial", Some(103), "partial"),
            ("failed", Some(104), "failed"), ("success", None, "partial"),
            ("success", Some(105), "success"),
        ] {
            run.status = status.into();
            run.finished_at = end;
            assert_eq!(build_30_day_history(std::slice::from_ref(&run), 110)[29].status, expected);
        }
    }

    #[test]
    fn recovery_bundle_encrypts_and_decrypts_with_argon2_aes_gcm() {
        let payload = json!({ "hostname": "feather", "shares": ["media", "photos"] });
        let enc = encrypt_recovery_bundle(&payload, "My-Strong-Bundle-Pass-99!").unwrap();
        assert_eq!(enc.format, "feather-recovery-bundle");
        assert!(!enc.ciphertext_b64.contains("feather"));

        let dec = decrypt_recovery_bundle(&enc, "My-Strong-Bundle-Pass-99!").unwrap();
        assert_eq!(dec, payload);

        // Wrong passphrase must fail authenticated decryption
        assert!(decrypt_recovery_bundle(&enc, "Wrong-Passphrase-123!").is_err());
    }
}
