//! Disks, SMART health and OpenZFS pools, datasets and snapshots.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};

use crate::{
    auth::AuthUser,
    db,
    disks::{self, Disk, SmartSummary},
    error::{ApiResult, AppError},
    state::AppState,
    sys,
    zfs::{self, Dataset, PoolStatus, PoolUsage, Snapshot},
};

// ---------------------------------------------------------------------------
// Disks
// ---------------------------------------------------------------------------

const SMART_TTL: Duration = Duration::from_secs(10 * 60);

/// SMART results per device. Reading SMART can take seconds per disk and
/// health changes slowly, so results are kept for ten minutes.
#[derive(Default)]
pub struct SmartCache(Mutex<HashMap<String, (Instant, Option<SmartSummary>)>>);

impl SmartCache {
    pub(crate) fn get(&self, path: &str) -> Option<Option<SmartSummary>> {
        let map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        map.get(path).filter(|(at, _)| at.elapsed() < SMART_TTL).map(|(_, s)| s.clone())
    }

    fn put(&self, path: &str, value: Option<SmartSummary>) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(path.to_owned(), (Instant::now(), value));
    }
}

pub(crate) async fn read_disks() -> ApiResult<Vec<Disk>> {
    const COLUMNS: &str = "NAME,PATH,SIZE,TYPE,FSTYPE,MOUNTPOINT,UUID,MODEL,SERIAL,ROTA,TRAN,RM,LABEL";
    // ID-LINK needs util-linux 2.39+ (Debian 13 has it); fall back without it.
    let with_id = sys::run("lsblk", ["-J", "-b", "-o", &format!("{COLUMNS},ID-LINK")], None, sys::SHORT).await?;
    let json = if with_id.success() {
        with_id.stdout
    } else {
        sys::run_ok("lsblk", ["-J", "-b", "-o", COLUMNS], sys::SHORT).await?
    };
    disks::parse_lsblk(&json).map_err(|e| AppError::Internal(anyhow::anyhow!(e)))
}

pub(crate) async fn read_smart(state: &AppState, path: &str, refresh: bool) -> Option<SmartSummary> {
    if !refresh {
        if let Some(cached) = state.smart_cache.get(path) {
            return cached;
        }
    }
    // `-n standby` leaves sleeping disks asleep.
    let summary = match sys::run("smartctl", ["-j", "-a", "-n", "standby", path], None, Duration::from_secs(30)).await {
        Ok(out) => disks::parse_smart(&out.stdout),
        Err(_) => None,
    };
    state.smart_cache.put(path, summary.clone());
    summary
}

#[derive(Deserialize)]
pub struct RefreshQuery {
    #[serde(default)]
    refresh: bool,
}

/// `GET /api/storage/disks?refresh=` — whole disks with partitions, usage and SMART.
pub async fn list_disks(
    _user: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<RefreshQuery>,
) -> ApiResult<Json<Vec<Disk>>> {
    let mut disks = read_disks().await?;
    let smart = futures_util::future::join_all(
        disks.iter().map(|d| read_smart(&state, &d.path, query.refresh)),
    )
    .await;
    for (disk, summary) in disks.iter_mut().zip(smart) {
        disk.smart = summary;
    }
    Ok(Json(disks))
}

// ---------------------------------------------------------------------------
// Pools
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pool {
    #[serde(flatten)]
    usage: PoolUsage,
    status: Option<PoolStatus>,
    scrubbing: bool,
    mountpoint: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageOverview {
    zfs_available: bool,
    pools: Vec<Pool>,
    datasets: Vec<Dataset>,
    snapshots: Vec<Snapshot>,
}

/// `GET /api/storage/zfs` — pools with their vdev trees, datasets and snapshots.
pub async fn zfs_overview(_user: AuthUser) -> ApiResult<Json<StorageOverview>> {
    let list = match sys::run("zpool", zfs::POOL_LIST_ARGS, None, sys::SHORT).await {
        Ok(out) if out.success() => out.stdout,
        Ok(out) => return Err(AppError::Internal(anyhow::anyhow!("zpool list: {}", out.error_text()))),
        Err(AppError::Unavailable(_)) => {
            return Ok(Json(StorageOverview { zfs_available: false, pools: vec![], datasets: vec![], snapshots: vec![] }));
        }
        Err(err) => return Err(err),
    };
    let statuses = zfs::parse_pool_status(&sys::run_ok("zpool", ["status", "-P"], sys::SHORT).await?);
    let datasets = zfs::parse_datasets(&sys::run_ok("zfs", zfs::DATASET_LIST_ARGS, sys::SHORT).await?);
    let snapshots = zfs::parse_snapshots(&sys::run_ok("zfs", zfs::SNAPSHOT_LIST_ARGS, sys::LONG).await?);

    let pools = zfs::parse_pool_list(&list)
        .into_iter()
        .map(|usage| {
            let status = statuses.iter().find(|s| s.name == usage.name).cloned();
            Pool {
                scrubbing: status.as_ref().is_some_and(PoolStatus::scrubbing),
                mountpoint: datasets.iter().find(|d| d.name == usage.name).and_then(|d| d.mountpoint.clone()),
                status,
                usage,
            }
        })
        .collect();
    Ok(Json(StorageOverview { zfs_available: true, pools, datasets, snapshots }))
}

#[derive(Deserialize)]
pub struct CreatePool {
    name: String,
    /// stripe, mirror, raidz1, raidz2 or raidz3.
    layout: String,
    /// Device paths as returned by `/api/storage/disks` (`path` or `byId`).
    disks: Vec<String>,
    #[serde(default = "default_compression")]
    compression: String,
    /// Must be true: every listed disk is erased.
    #[serde(default)]
    wipe: bool,
}

fn default_compression() -> String {
    "zstd".into()
}

fn check_compression(value: &str) -> ApiResult<()> {
    const ALLOWED: [&str; 6] = ["off", "lz4", "zstd", "zstd-fast", "gzip", "on"];
    if ALLOWED.contains(&value) || (value.starts_with("zstd-") && value[5..].parse::<u8>().is_ok_and(|l| (1..=19).contains(&l))) {
        Ok(())
    } else {
        Err(AppError::BadRequest(format!("unsupported compression `{value}`")))
    }
}

/// `POST /api/storage/pools` — create a pool mounted at `/DATA/<name>`.
pub async fn create_pool(
    user: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreatePool>,
) -> ApiResult<StatusCode> {
    user.require_admin()?;
    if !body.wipe {
        return Err(AppError::BadRequest("confirm that the selected disks may be erased".into()));
    }
    if !zfs::valid_pool_name(&body.name) {
        return Err(AppError::BadRequest("pool names start with a letter and use letters, digits, '-', '_' or '.'".into()));
    }
    let reserved = ["AppData", "Media", "Downloads", "Documents", "Backups"];
    if reserved.iter().any(|r| r.eq_ignore_ascii_case(&body.name)) {
        return Err(AppError::BadRequest(format!("`{}` is used by Feather itself; choose another name", body.name)));
    }
    let min = zfs::min_disks(&body.layout).ok_or_else(|| AppError::BadRequest("unknown pool layout".into()))?;
    if body.disks.len() < min {
        return Err(AppError::BadRequest(format!("{} needs at least {min} disks", body.layout)));
    }
    check_compression(&body.compression)?;

    // Only whole, unused disks may be given to ZFS.
    let known = read_disks().await?;
    let mut devices = Vec::new();
    for requested in &body.disks {
        let disk = known
            .iter()
            .find(|d| &d.path == requested || d.by_id.as_ref() == Some(requested))
            .ok_or_else(|| AppError::BadRequest(format!("{requested} is not a disk on this server")))?;
        if disk.usage != "free" && disk.usage != "formatted" {
            return Err(AppError::BadRequest(format!(
                "{} is in use ({}) and cannot be added to a pool",
                disk.path, disk.usage
            )));
        }
        let device = disk.by_id.clone().unwrap_or_else(|| disk.path.clone());
        if devices.contains(&device) {
            return Err(AppError::BadRequest(format!("{} is listed twice", disk.path)));
        }
        devices.push(device);
    }

    let mountpoint = PathBuf::from("/DATA").join(&body.name);
    if mountpoint.exists() && std::fs::read_dir(&mountpoint).map(|mut d| d.next().is_some()).unwrap_or(true) {
        return Err(AppError::Conflict(format!("{} already exists and is not empty", mountpoint.display())));
    }

    let mut args: Vec<String> = [
        "create", "-f", "-o", "ashift=12", "-O", "atime=off", "-O", "xattr=sa", "-O", "acltype=posixacl",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    args.extend(["-O".into(), format!("compression={}", body.compression)]);
    args.extend(["-m".into(), mountpoint.to_string_lossy().into_owned(), body.name.clone()]);
    if body.layout != "stripe" {
        args.push(body.layout.clone());
    }
    args.extend(devices.iter().cloned());

    sys::run_ok("zpool", &args, sys::LONG).await?;
    db::audit(
        &state.db,
        Some(&user.username),
        "storage.pool_create",
        Some(&format!("{} {} {}", body.name, body.layout, devices.join(" "))),
        None,
    )
    .await;
    Ok(StatusCode::CREATED)
}

#[derive(Deserialize)]
pub struct Confirm {
    /// The pool's name, typed again by the user.
    confirm: String,
}

/// `DELETE /api/storage/pools/{name}` — destroys the pool and all its data.
pub async fn destroy_pool(
    user: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(body): Json<Confirm>,
) -> ApiResult<StatusCode> {
    user.require_admin()?;
    if !zfs::valid_pool_name(&name) || body.confirm != name {
        return Err(AppError::BadRequest("type the pool name to confirm".into()));
    }
    sys::run_ok("zpool", ["destroy", name.as_str()], sys::LONG).await?;
    sqlx::query("DELETE FROM snapshot_schedules WHERE dataset = ? OR dataset LIKE ?")
        .bind(&name)
        .bind(format!("{name}/%"))
        .execute(&state.db)
        .await?;
    db::audit(&state.db, Some(&user.username), "storage.pool_destroy", Some(&name), None).await;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /api/storage/pools/{name}/scrub` (`?stop=true` cancels a running scrub).
#[derive(Deserialize)]
pub struct ScrubQuery {
    #[serde(default)]
    stop: bool,
}

pub async fn scrub_pool(
    user: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
    Query(query): Query<ScrubQuery>,
) -> ApiResult<StatusCode> {
    user.require_admin()?;
    if !zfs::valid_pool_name(&name) {
        return Err(AppError::NotFound);
    }
    let _guard = state.lock_stack("__disk_maintenance")?;
    if !query.stop { super::insights::allow_scrub(&state,&name).await?; }
    let args: Vec<&str> = if query.stop { vec!["scrub", "-s", &name] } else { vec!["scrub", &name] };
    sys::run_ok("zpool", args, sys::SHORT).await?;
    db::audit(&state.db, Some(&user.username), if query.stop { "storage.scrub_stop" } else { "storage.scrub" }, Some(&name), None).await;
    Ok(StatusCode::ACCEPTED)
}

// ---------------------------------------------------------------------------
// Datasets
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct DatasetBody {
    name: String,
    compression: Option<String>,
    /// Bytes; 0 or null removes the quota.
    quota: Option<u64>,
}

/// `POST /api/storage/datasets`
pub async fn create_dataset(
    user: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<DatasetBody>,
) -> ApiResult<StatusCode> {
    user.require_admin()?;
    if !zfs::valid_dataset_name(&body.name) || !body.name.contains('/') {
        return Err(AppError::BadRequest("dataset names look like pool/name, using letters, digits, '-', '_' or '.'".into()));
    }
    let mut args: Vec<String> = vec!["create".into(), "-p".into()];
    if let Some(c) = &body.compression {
        check_compression(c)?;
        args.extend(["-o".into(), format!("compression={c}")]);
    }
    if let Some(q) = body.quota.filter(|q| *q > 0) {
        args.extend(["-o".into(), format!("quota={q}")]);
    }
    args.push(body.name.clone());
    sys::run_ok("zfs", &args, sys::SHORT).await?;
    db::audit(&state.db, Some(&user.username), "storage.dataset_create", Some(&body.name), None).await;
    Ok(StatusCode::CREATED)
}

/// `PATCH /api/storage/datasets` — change compression and/or quota.
pub async fn update_dataset(
    user: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<DatasetBody>,
) -> ApiResult<StatusCode> {
    user.require_admin()?;
    if !zfs::valid_dataset_name(&body.name) {
        return Err(AppError::BadRequest("invalid dataset name".into()));
    }
    if let Some(c) = &body.compression {
        check_compression(c)?;
        sys::run_ok("zfs", ["set", &format!("compression={c}"), &body.name], sys::SHORT).await?;
    }
    if let Some(q) = body.quota {
        let value = if q == 0 { "none".to_owned() } else { q.to_string() };
        sys::run_ok("zfs", ["set", &format!("quota={value}"), &body.name], sys::SHORT).await?;
    }
    db::audit(&state.db, Some(&user.username), "storage.dataset_update", Some(&body.name), None).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct NameQuery {
    name: String,
    #[serde(default)]
    recursive: bool,
}

/// `DELETE /api/storage/datasets?name=&recursive=` — a pool's root cannot be removed here.
pub async fn destroy_dataset(
    user: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<NameQuery>,
) -> ApiResult<StatusCode> {
    user.require_admin()?;
    if !zfs::valid_dataset_name(&query.name) || !query.name.contains('/') {
        return Err(AppError::BadRequest("only child datasets can be removed here; destroy the pool instead".into()));
    }
    let mut args = vec!["destroy"];
    if query.recursive {
        args.push("-r");
    }
    args.push(&query.name);
    sys::run_ok("zfs", args, sys::LONG).await?;
    sqlx::query("DELETE FROM snapshot_schedules WHERE dataset = ? OR dataset LIKE ?")
        .bind(&query.name)
        .bind(format!("{}/%", query.name))
        .execute(&state.db)
        .await?;
    db::audit(&state.db, Some(&user.username), "storage.dataset_destroy", Some(&query.name), None).await;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Snapshots
// ---------------------------------------------------------------------------

fn timestamp() -> String {
    let now = time::OffsetDateTime::now_utc();
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        now.year(),
        u8::from(now.month()),
        now.day(),
        now.hour(),
        now.minute(),
        now.second()
    )
}

#[derive(Deserialize)]
pub struct CreateSnapshot {
    dataset: String,
    /// Optional label; defaults to `manual-<timestamp>`.
    label: Option<String>,
    #[serde(default)]
    recursive: bool,
}

/// `POST /api/storage/snapshots`
pub async fn create_snapshot(
    user: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateSnapshot>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    user.require_admin()?;
    let label = body
        .label
        .map(|l| l.trim().replace(' ', "-"))
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| format!("manual-{}", timestamp()));
    let name = format!("{}@{label}", body.dataset);
    if !zfs::valid_snapshot_name(&name) {
        return Err(AppError::BadRequest("invalid dataset or snapshot label".into()));
    }
    let mut args = vec!["snapshot"];
    if body.recursive {
        args.push("-r");
    }
    args.push(&name);
    sys::run_ok("zfs", args, sys::SHORT).await?;
    db::audit(&state.db, Some(&user.username), "storage.snapshot", Some(&name), None).await;
    Ok((StatusCode::CREATED, Json(serde_json::json!({ "name": name }))))
}

/// `DELETE /api/storage/snapshots?name=`
pub async fn destroy_snapshot(
    user: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<NameQuery>,
) -> ApiResult<StatusCode> {
    user.require_admin()?;
    if !zfs::valid_snapshot_name(&query.name) {
        return Err(AppError::BadRequest("invalid snapshot name".into()));
    }
    sys::run_ok("zfs", ["destroy", query.name.as_str()], sys::SHORT).await?;
    db::audit(&state.db, Some(&user.username), "storage.snapshot_destroy", Some(&query.name), None).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rollback {
    name: String,
    /// Required when newer snapshots exist; they are destroyed.
    #[serde(default)]
    destroy_newer: bool,
}

/// `POST /api/storage/snapshots/rollback`
pub async fn rollback_snapshot(
    user: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<Rollback>,
) -> ApiResult<StatusCode> {
    user.require_admin()?;
    if !zfs::valid_snapshot_name(&body.name) {
        return Err(AppError::BadRequest("invalid snapshot name".into()));
    }
    let mut args = vec!["rollback"];
    if body.destroy_newer {
        args.push("-r");
    }
    args.push(&body.name);
    let out = sys::run("zfs", args, None, sys::LONG).await?;
    if !out.success() {
        let text = out.error_text();
        if text.contains("more recent snapshots") {
            return Err(AppError::Conflict(
                "newer snapshots exist; rolling back will delete them".into(),
            ));
        }
        return Err(AppError::BadRequest(format!("zfs: {text}")));
    }
    db::audit(&state.db, Some(&user.username), "storage.rollback", Some(&body.name), None).await;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Snapshot schedules
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    id: i64,
    dataset: String,
    frequency: String,
    keep: i64,
    enabled: bool,
    last_run: Option<i64>,
    last_error: Option<String>,
}

/// `GET /api/storage/schedules`
pub async fn schedules(_user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Vec<Schedule>>> {
    Ok(Json(
        sqlx::query_as("SELECT id, dataset, frequency, keep, enabled, last_run, last_error FROM snapshot_schedules ORDER BY dataset, frequency")
            .fetch_all(&state.db)
            .await?,
    ))
}

#[derive(Deserialize)]
pub struct ScheduleBody {
    dataset: String,
    frequency: String,
    keep: i64,
    #[serde(default = "yes")]
    enabled: bool,
}

fn yes() -> bool {
    true
}

/// `PUT /api/storage/schedules` — create or update the schedule for a dataset and frequency.
pub async fn save_schedule(
    user: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<ScheduleBody>,
) -> ApiResult<StatusCode> {
    user.require_admin()?;
    if !zfs::valid_dataset_name(&body.dataset) {
        return Err(AppError::BadRequest("invalid dataset".into()));
    }
    if period(&body.frequency).is_none() {
        return Err(AppError::BadRequest("frequency must be hourly, daily or weekly".into()));
    }
    if !(1..=1000).contains(&body.keep) {
        return Err(AppError::BadRequest("keep between 1 and 1000 snapshots".into()));
    }
    sqlx::query(
        "INSERT INTO snapshot_schedules (dataset, frequency, keep, enabled, created_at) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (dataset, frequency) DO UPDATE SET keep = excluded.keep, enabled = excluded.enabled",
    )
    .bind(&body.dataset)
    .bind(&body.frequency)
    .bind(body.keep)
    .bind(body.enabled)
    .bind(db::now())
    .execute(&state.db)
    .await?;
    db::audit(&state.db, Some(&user.username), "storage.schedule", Some(&format!("{} {}", body.dataset, body.frequency)), None).await;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /api/storage/schedules/{id}`
pub async fn delete_schedule(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<StatusCode> {
    user.require_admin()?;
    sqlx::query("DELETE FROM snapshot_schedules WHERE id = ?").bind(id).execute(&state.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn period(frequency: &str) -> Option<i64> {
    Some(match frequency {
        "hourly" => 3600,
        "daily" => 86_400,
        "weekly" => 7 * 86_400,
        _ => return None,
    })
}

/// Background task: takes due snapshots every minute and prunes old ones.
/// Only snapshots named `feather-<frequency>-…` are ever pruned.
pub fn spawn_scheduler(state: AppState) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        loop {
            tick.tick().await;
            if let Err(err) = run_due_schedules(&state).await {
                tracing::debug!(error = %err, "snapshot scheduler skipped");
            }
        }
    });
}

async fn run_due_schedules(state: &AppState) -> ApiResult<()> {
    let due: Vec<Schedule> = sqlx::query_as(
        "SELECT id, dataset, frequency, keep, enabled, last_run, last_error FROM snapshot_schedules WHERE enabled = 1",
    )
    .fetch_all(&state.db)
    .await?;
    let now = db::now();
    for schedule in due {
        let Some(every) = period(&schedule.frequency) else { continue };
        if schedule.last_run.is_some_and(|last| now - last < every) {
            continue;
        }
        let prefix = format!("feather-{}-", schedule.frequency);
        let name = format!("{}@{prefix}{}", schedule.dataset, timestamp());
        let result = async {
            sys::run_ok("zfs", ["snapshot", name.as_str()], sys::SHORT).await?;
            let listing = sys::run_ok(
                "zfs",
                ["list", "-Hp", "-t", "snapshot", "-o", "name,used,referenced,creation", "-s", "creation", "-d", "1", schedule.dataset.as_str()],
                sys::LONG,
            )
            .await?;
            let ours: Vec<_> = zfs::parse_snapshots(&listing)
                .into_iter()
                .filter(|s| s.dataset == schedule.dataset && s.snapshot.starts_with(&prefix))
                .collect();
            let excess = ours.len().saturating_sub(schedule.keep as usize);
            for old in ours.iter().take(excess) {
                sys::run_ok("zfs", ["destroy", old.name.as_str()], sys::SHORT).await?;
            }
            ApiResult::Ok(())
        }
        .await;
        let error = result.err().map(|e| e.to_string());
        if let Some(e) = &error {
            tracing::warn!(dataset = %schedule.dataset, error = %e, "scheduled snapshot failed");
        }
        sqlx::query("UPDATE snapshot_schedules SET last_run = ?, last_error = ? WHERE id = ?")
            .bind(now)
            .bind(error)
            .bind(schedule.id)
            .execute(&state.db)
            .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compression_values() {
        assert!(check_compression("zstd").is_ok());
        assert!(check_compression("zstd-3").is_ok());
        assert!(check_compression("lz4").is_ok());
        assert!(check_compression("zstd-42").is_err());
        assert!(check_compression("rm -rf").is_err());
    }

    #[test]
    fn snapshot_timestamps_are_valid_names() {
        let name = format!("tank/media@feather-daily-{}", timestamp());
        assert!(zfs::valid_snapshot_name(&name), "{name}");
    }
}
