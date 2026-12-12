//! Server insights without AI: why the server last restarted, when storage
//! will run out at the current rate, and how the internet connection has been.
//! Everything here is plain rules and statistics, labelled as estimates where
//! it is one.

use axum::{Json, extract::State};
use feather_core::protocol::Op;
use serde_json::{Value, json};

use crate::{auth::AuthUser, db, error::ApiResult, state::AppState, sys};

use super::security::{setting_get, setting_set};

fn boot_id() -> String {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id").map(|s| s.trim().to_string()).unwrap_or_else(|_| "dev".into())
}

/// `GET /api/system/restart-report` — why the previous boot ended. Worked out
/// once per boot (it reads the journal through the agent) and kept.
pub async fn restart_report(_user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let boot = boot_id();
    let key = format!("restart_report:{boot}");
    let mut report: Value = match setting_get(&state.db, &key).await? {
        Some(saved) => serde_json::from_str(&saved).unwrap_or(Value::Null),
        None => Value::Null,
    };
    if report.is_null() {
        report = sys::agent()?.action(Op::BootReport).await?;
        // Who asked for it, when Feather itself did the restart.
        if let Some(last) = report.get("lastLogAt").and_then(Value::as_i64) {
            let by: Option<(Option<String>, String)> = sqlx::query_as(
                "SELECT username, action FROM audit_log WHERE action IN ('system.reboot','system.shutdown','system.poweroff')
                 AND ts BETWEEN ? AND ? ORDER BY ts DESC LIMIT 1",
            )
            .bind(last - 900)
            .bind(last + 60)
            .fetch_optional(&state.db)
            .await?;
            if let Some((user, action)) = by {
                report["requestedBy"] = json!({ "username": user, "action": action });
            }
        }
        setting_set(&state.db, &key, &report.to_string()).await?;
    }
    let dismissed = setting_get(&state.db, "restart_report_dismissed").await?.as_deref() == Some(boot.as_str());
    report["dismissed"] = json!(dismissed);
    report["uptimeSecs"] = json!(sysinfo::System::uptime());
    Ok(Json(report))
}

/// `POST /api/system/restart-report/dismiss` — hide the Overview card for this boot.
pub async fn dismiss_restart_report(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    setting_set(&state.db, "restart_report_dismissed", &boot_id()).await?;
    db::audit(&state.db, Some(&user.username), "insights.restart_dismissed", None, None).await;
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------------------
// Irreplaceability ranking + what is growing
// ---------------------------------------------------------------------------

use std::path::{Path, PathBuf};

use axum::http::StatusCode;
use serde::Deserialize;

/// How much losing a folder would hurt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Protection {
    /// Can't be made again: phone and PC backups, documents, personal photos.
    Irreplaceable,
    /// Apps' own data (settings, databases): painful to lose, often rebuildable.
    Important,
    /// Can be downloaded or rebuilt: movies, music libraries, downloads, caches.
    Replaceable,
}

/// Fixed rules for a top-level virtual folder (e.g. "/Backups/pixel/Camera").
/// `gallery` holds the folders of Gallery libraries; `marks` the user's own choices.
pub fn classify(folder: &str, gallery: &[String], marks: &[(String, String)]) -> Protection {
    let lower = folder.to_ascii_lowercase();
    // The user's own mark on this folder or a parent wins.
    if let Some((_, class)) = marks
        .iter()
        .filter(|(p, _)| folder == p || folder.starts_with(&format!("{}/", p.trim_end_matches('/'))))
        .max_by_key(|(p, _)| p.len())
    {
        return match class.as_str() {
            "irreplaceable" => Protection::Irreplaceable,
            "important" => Protection::Important,
            _ => Protection::Replaceable,
        };
    }
    if gallery.iter().any(|g| folder == g || folder.starts_with(&format!("{}/", g.trim_end_matches('/')))) {
        return Protection::Irreplaceable;
    }
    let first = lower.trim_start_matches('/').split('/').next().unwrap_or("");
    match first {
        "backups" | "documents" | "photos" | "pictures" | "camera" | "dcim" | "home" | "users" | "inbox" => Protection::Irreplaceable,
        "appdata" | "apps" | "config" => Protection::Important,
        "media" | "movies" | "tv" | "shows" | "music" | "downloads" | "download" | "torrents" | "cache" | ".feather-trash" => {
            Protection::Replaceable
        }
        // Unknown folders are treated as personal until marked otherwise.
        _ => Protection::Irreplaceable,
    }
}

/// Folders measured each night: every top-level folder, plus one level down
/// inside /Backups (one entry per device).
fn measured_folders(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let Ok(top) = std::fs::read_dir(root) else { return out };
    for e in top.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) || name.starts_with('.') && name != ".feather-trash" {
            continue;
        }
        if name.eq_ignore_ascii_case("Backups")
            && let Ok(devices) = std::fs::read_dir(e.path())
        {
            for d in devices.flatten() {
                if d.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    out.push(format!("/{name}/{}", d.file_name().to_string_lossy()));
                }
            }
            continue;
        }
        out.push(format!("/{name}"));
    }
    out.sort();
    out
}

/// Total size and file count under a folder (does not follow links).
fn folder_size(path: &Path) -> (u64, u64) {
    let (mut bytes, mut files) = (0u64, 0u64);
    let mut stack: Vec<PathBuf> = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push(e.path());
            } else if ft.is_file() {
                if let Ok(m) = e.metadata() {
                    bytes += m.len();
                    files += 1;
                }
            }
        }
    }
    (bytes, files)
}

/// Measures folder sizes once a day (shortly after start, then every 24 h).
pub fn spawn_folder_sizes(state: AppState) {
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(90)).await;
        loop {
            let day = db::now() / 86_400;
            let done: Option<i64> = sqlx::query_scalar("SELECT 1 FROM folder_sizes WHERE day = ? LIMIT 1")
                .bind(day)
                .fetch_optional(&state.db)
                .await
                .ok()
                .flatten();
            if done.is_none() {
                let root = state.cfg.files_root.clone();
                let sizes = tokio::task::spawn_blocking(move || {
                    measured_folders(&root)
                        .into_iter()
                        .map(|f| {
                            let (b, n) = folder_size(&root.join(f.trim_start_matches('/')));
                            (f, b, n)
                        })
                        .collect::<Vec<_>>()
                })
                .await
                .unwrap_or_default();
                for (folder, bytes, files) in sizes {
                    let _ = sqlx::query("INSERT OR REPLACE INTO folder_sizes (day, folder, bytes, files) VALUES (?, ?, ?, ?)")
                        .bind(day)
                        .bind(&folder)
                        .bind(bytes as i64)
                        .bind(files as i64)
                        .execute(&state.db)
                        .await;
                }
                let _ = sqlx::query("DELETE FROM folder_sizes WHERE day < ?").bind(day - 400).execute(&state.db).await;
            }
            tokio::time::sleep(std::time::Duration::from_secs(6 * 3600)).await;
        }
    });
}

async fn gallery_folders(state: &AppState) -> Vec<String> {
    sqlx::query_scalar::<_, String>("SELECT path FROM media_libraries WHERE kind = 'gallery'")
        .fetch_all(&state.db)
        .await
        .unwrap_or_default()
}

async fn marks(state: &AppState) -> Vec<(String, String)> {
    sqlx::query_as("SELECT path, class FROM protection_marks").fetch_all(&state.db).await.unwrap_or_default()
}

/// `GET /api/insights/storage` — every measured folder with its class, size
/// and growth over 30 days, plus totals per class and the disk-full forecast.
pub async fn storage(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let day = db::now() / 86_400;
    let latest: Option<i64> = sqlx::query_scalar("SELECT MAX(day) FROM folder_sizes").fetch_one(&state.db).await?;
    let gallery = gallery_folders(&state).await;
    let marks = marks(&state).await;
    let mut folders = Vec::new();
    let mut totals = json!({ "irreplaceable": 0i64, "important": 0i64, "replaceable": 0i64 });
    if let Some(latest) = latest {
        let rows: Vec<(String, i64, i64)> = sqlx::query_as("SELECT folder, bytes, files FROM folder_sizes WHERE day = ?")
            .bind(latest)
            .fetch_all(&state.db)
            .await?;
        for (folder, bytes, files) in rows {
            let before: Option<i64> = sqlx::query_scalar(
                "SELECT bytes FROM folder_sizes WHERE folder = ? AND day >= ? ORDER BY day ASC LIMIT 1",
            )
            .bind(&folder)
            .bind(day - 30)
            .fetch_optional(&state.db)
            .await?;
            let first_day: Option<i64> = sqlx::query_scalar("SELECT MIN(day) FROM folder_sizes WHERE folder = ? AND day >= ?")
                .bind(&folder)
                .bind(day - 30)
                .fetch_one(&state.db)
                .await?;
            let class = classify(&folder, &gallery, &marks);
            let key = match class {
                Protection::Irreplaceable => "irreplaceable",
                Protection::Important => "important",
                Protection::Replaceable => "replaceable",
            };
            totals[key] = json!(totals[key].as_i64().unwrap_or(0) + bytes);
            folders.push(json!({
                "folder": folder,
                "class": class,
                "bytes": bytes,
                "files": files,
                "growth": before.map(|b| bytes - b),
                "growthDays": first_day.map(|d| latest - d),
            }));
        }
    }
    folders.sort_by_key(|f| -f["bytes"].as_i64().unwrap_or(0));
    let volumes = super::pulse::volume_forecasts(user, State(state.clone())).await?.0;
    Ok(Json(json!({ "measuredDay": latest, "folders": folders, "totals": totals, "volumes": volumes })))
}

#[derive(Deserialize)]
pub struct Mark {
    path: String,
    /// irreplaceable | important | replaceable | auto
    class: String,
}

/// `PUT /api/insights/protection` — mark a folder yourself (or `auto` to clear).
pub async fn set_mark(user: AuthUser, State(state): State<AppState>, Json(m): Json<Mark>) -> ApiResult<StatusCode> {
    user.require_admin()?;
    let path = format!("/{}", m.path.trim().trim_matches('/'));
    if path.contains("..") || path.len() > 512 {
        return Err(crate::error::AppError::BadRequest("Choose a folder inside your files".into()));
    }
    match m.class.as_str() {
        "auto" => {
            sqlx::query("DELETE FROM protection_marks WHERE path = ?").bind(&path).execute(&state.db).await?;
        }
        "irreplaceable" | "important" | "replaceable" => {
            sqlx::query("INSERT OR REPLACE INTO protection_marks (path, class) VALUES (?, ?)")
                .bind(&path)
                .bind(&m.class)
                .execute(&state.db)
                .await?;
        }
        _ => return Err(crate::error::AppError::BadRequest("Unknown protection class".into())),
    }
    db::audit(&state.db, Some(&user.username), "insights.protection_mark", Some(&format!("{path} = {}", m.class)), None).await;
    Ok(StatusCode::NO_CONTENT)
}

fn independent_copies(path: &Path, rows: &[(String,bool,String)]) -> (usize,bool) {
    use std::collections::HashSet;
    let mut repositories = HashSet::new();
    let mut used = HashSet::new();
    let mut copies = 1;
    let mut offsite = false;
    for (id,off,raw) in rows {
        let Ok(e) = serde_json::from_str::<Value>(raw) else {continue};
        let Some(source) = path.to_str() else {continue};
        if !e["paths"].as_array().into_iter().flatten().filter_map(Value::as_str)
            .any(|root| path.starts_with(root)) || e["sourceDisks"][source].is_null() {continue}
        if id.is_empty() || !repositories.insert(id) {continue}
        offsite |= off;
        let Some(src) = e["sourceDisks"][source].as_array() else {continue};
        let Some(dst) = e["disks"].as_array() else {continue};
        // A remote address/flag alone cannot establish independent physical media.
        let disks: Vec<_> = dst.iter().filter_map(Value::as_str).collect();
        if src.is_empty() || disks.is_empty() || disks.len()!=dst.len()
            || src.iter().any(|d| d.as_str().is_none_or(|name| disks.contains(&name)))
            || disks.iter().any(|d| used.contains(*d)) { continue }
        used.extend(disks.into_iter().map(str::to_owned));
        copies += 1;
    }
    (copies,offsite)
}

/// `GET /api/insights/protection` — how well the irreplaceable folders are kept:
/// copies (the original plus each backup destination that covered it with a
/// successful run in the last 8 days) and whether one of them is off-site.
pub async fn protection(_user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let root = state.cfg.files_root.clone();
    let gallery = gallery_folders(&state).await;
    let marks = marks(&state).await;
    let folders = {
        let r = root.clone();
        tokio::task::spawn_blocking(move || measured_folders(&r)).await.unwrap_or_default()
    };
    let latest: Option<i64> = sqlx::query_scalar("SELECT MAX(day) FROM folder_sizes").fetch_one(&state.db).await?;
    let evidence: Vec<(String, bool, String)> = sqlx::query_as(
        "SELECT r.repository_id, d.offsite, r.evidence FROM backup_runs r
         JOIN backup_destinations d ON d.id=r.destination_id WHERE r.kind='backup'
         AND r.status='success' AND r.retained=1 AND r.snapshot_id IS NOT NULL
         AND r.finished_at BETWEEN ? AND ? ORDER BY r.finished_at DESC")
        .bind(db::now()-8*86400).bind(db::now()).fetch_all(&state.db).await?;
    let mut out = Vec::new();
    for folder in folders {
        let class = classify(&folder, &gallery, &marks);
        if class != Protection::Irreplaceable {
            continue;
        }
        let abs = root.join(folder.trim_start_matches('/'));
        let (copies, offsite) = independent_copies(&abs, &evidence);
        let bytes: Option<i64> = match latest {
            Some(d) => sqlx::query_scalar("SELECT bytes FROM folder_sizes WHERE day = ? AND folder = ?")
                .bind(d)
                .bind(&folder)
                .fetch_optional(&state.db)
                .await?,
            None => None,
        };
        out.push(json!({ "folder": folder, "bytes": bytes, "copies": copies, "offsite": offsite }));
    }
    let unprotected = out.iter().filter(|f| f["copies"].as_i64() == Some(1)).count();
    let no_offsite = out.iter().filter(|f| f["offsite"] == json!(false)).count();
    Ok(Json(json!({ "folders": out, "unprotected": unprotected, "withoutOffsite": no_offsite })))
}

#[cfg(test)]
mod tests {
    #[test]
    fn evacuation_needs_positive_independent_health_evidence() {
        let mut devices = feather_core::disks::parse_lsblk(r#"{"blockdevices":[
            {"type":"disk","name":"sda","path":"/dev/sda","size":9999,"serial":"A"},
            {"type":"disk","name":"sdb","path":"/dev/sdb","size":9999,"serial":"B"}]}"#).unwrap();
        let mut dest=devices.pop().unwrap();
        let bad=devices.pop().unwrap();
        assert!(!safe_target(&bad,&dest));
        dest.smart=feather_core::disks::parse_smart(r#"{"smart_status":{"passed":true}}"#);
        assert!(safe_target(&bad,&dest));
        assert!(!safe_target(&dest,&dest));
        dest.smart.as_mut().unwrap().pending_sectors=Some(1);
        assert!(!safe_target(&bad,&dest));
    }

    #[test]
    fn same_disk_unknown_and_duplicate_repositories_add_no_copies() {
        let row = |id: &str, dst: &[&str]| (id.to_string(),false,serde_json::json!({
            "paths":["/DATA/Photos"], "sourceDisks":{"/DATA/Photos/Family":["a"]},"disks":dst
        }).to_string());
        let rows = vec![row("one",&["b"]),row("one",&["c"]),row("two",&["b"]),
                        row("three",&["a"]),row("other",&[]),row("four",&["d"])];
        assert_eq!(super::independent_copies(std::path::Path::new("/DATA/Photos/Family"),&rows),(3,false));
        assert_eq!(super::independent_copies(std::path::Path::new("/DATA/Photos/New"),&rows),(1,false));
        assert_eq!(super::independent_copies(std::path::Path::new("/DATA/Photos2"),&rows),(1,false));
    }

    use super::*;

    #[test]
    fn classification_rules() {
        let g = vec!["/Photos/Family".to_string()];
        let none: Vec<(String, String)> = vec![];
        assert_eq!(classify("/Backups/pixel-9", &g, &none), Protection::Irreplaceable);
        assert_eq!(classify("/Media", &g, &none), Protection::Replaceable);
        assert_eq!(classify("/AppData", &g, &none), Protection::Important);
        assert_eq!(classify("/Downloads", &g, &none), Protection::Replaceable);
        assert_eq!(classify("/Something", &g, &none), Protection::Irreplaceable);
        let marks = vec![("/Media/Home videos".to_string(), "irreplaceable".to_string())];
        assert_eq!(classify("/Media/Home videos", &g, &marks), Protection::Irreplaceable);
        assert_eq!(classify("/Media", &g, &marks), Protection::Replaceable);
    }

    #[test]
    fn measures_sizes() {
        let dir = std::env::temp_dir().join(format!("feather-insights-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Backups/phone/DCIM")).unwrap();
        std::fs::create_dir_all(dir.join("Media")).unwrap();
        std::fs::write(dir.join("Backups/phone/DCIM/a.jpg"), b"12345").unwrap();
        std::fs::write(dir.join("Media/m.mkv"), b"123").unwrap();
        assert_eq!(measured_folders(&dir), vec!["/Backups/phone".to_string(), "/Media".to_string()]);
        assert_eq!(folder_size(&dir.join("Backups/phone")), (5, 1));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ---------------------------------------------------------------------------
// Grab-and-go drive
// ---------------------------------------------------------------------------

const GRAB_KEY: &str = "grab_and_go";

#[derive(serde::Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct GrabConfig {
    uuid: String,
    destination_id: i64,
    job_id: i64,
}

async fn grab_config(state: &AppState) -> Option<GrabConfig> {
    setting_get(&state.db, GRAB_KEY).await.ok().flatten().and_then(|s| serde_json::from_str(&s).ok())
}

/// Absolute paths of every irreplaceable folder right now.
async fn irreplaceable_paths(state: &AppState) -> Vec<String> {
    let root = state.cfg.files_root.clone();
    let gallery = gallery_folders(state).await;
    let marks = marks(state).await;
    let r = root.clone();
    let folders = tokio::task::spawn_blocking(move || measured_folders(&r)).await.unwrap_or_default();
    folders
        .into_iter()
        .filter(|f| classify(f, &gallery, &marks) == Protection::Irreplaceable)
        .map(|f| root.join(f.trim_start_matches('/')).display().to_string())
        .collect()
}

#[derive(Deserialize)]
pub struct GrabSetup {
    uuid: String,
    passphrase: String,
}

/// `POST /api/insights/grab-and-go` — turn a plugged-in USB drive into the
/// grab-and-go drive: an encrypted copy of everything irreplaceable.
pub async fn grab_setup(user: AuthUser, State(state): State<AppState>, headers: axum::http::HeaderMap, Json(b): Json<GrabSetup>) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    super::approvals::guard(&state, &user, &headers, "Set up a grab-and-go drive").await?;
    if !feather_core::grab::valid_uuid(&b.uuid) {
        return Err(crate::error::AppError::BadRequest("Choose a drive from the list".into()));
    }
    if b.passphrase.chars().count() < 10 {
        return Err(crate::error::AppError::BadRequest("Use a passphrase of at least 10 characters, and write it down".into()));
    }
    let mounted = sys::agent()?.action(Op::GrabAndGoPrepare { uuid: b.uuid.clone() }).await?;
    let at = mounted.get("mountPoint").and_then(Value::as_str).unwrap_or(feather_core::grab::MOUNT).to_string();
    let target = format!("{at}/feather-backup");
    let mut idb = [0u8; 8];
    rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut idb);
    let key_id = format!("dest_{}", hex::encode(idb));
    sys::agent()?
        .action(Op::BackupInit { key_id: key_id.clone(), kind: "usb".into(), target: target.clone(), password: b.passphrase })
        .await?;
    // Replace an earlier grab-and-go setup, keeping its old copy on disk.
    if let Some(old) = grab_config(&state).await {
        let _ = sqlx::query("DELETE FROM backup_jobs WHERE id = ?").bind(old.job_id).execute(&state.db).await;
    }
    let name = format!("Grab-and-go drive {}", &b.uuid[..b.uuid.len().min(9)]);
    let dest_id = sqlx::query(
        "INSERT INTO backup_destinations (name, kind, target, offsite, key_id, created_at) VALUES (?, 'usb', ?, 0, ?, ?)",
    )
    .bind(&name)
    .bind(&target)
    .bind(&key_id)
    .bind(db::now())
    .execute(&state.db)
    .await
    .map_err(|_| crate::error::AppError::Conflict("That drive is already set up as a grab-and-go drive".into()))?
    .last_insert_rowid();
    let sources = serde_json::to_string(&irreplaceable_paths(&state).await).map_err(|e| crate::error::AppError::Internal(e.into()))?;
    let job_id = sqlx::query(
        "INSERT INTO backup_jobs (name, destination_id, source_paths, app_aware, schedule, keep_daily, keep_weekly, keep_monthly)
         VALUES (?, ?, ?, 0, 'manual', 3, 4, 12)",
    )
    .bind(&name)
    .bind(dest_id)
    .bind(&sources)
    .execute(&state.db)
    .await?
    .last_insert_rowid();
    let cfg = GrabConfig { uuid: b.uuid, destination_id: dest_id, job_id };
    setting_set(&state.db, GRAB_KEY, &serde_json::to_string(&cfg).map_err(|e| crate::error::AppError::Internal(e.into()))?).await?;
    db::audit(&state.db, Some(&user.username), "insights.grab_and_go_setup", Some(&name), None).await;
    let started = super::backups::start_backup(&state, job_id, &user.username, false).await.ok();
    Ok(Json(json!({ "mountPoint": at, "jobId": job_id, "started": started.is_some() })))
}

/// `GET /api/insights/grab-and-go` — set up?, plugged in?, last copy.
pub async fn grab_status(_user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let Some(cfg) = grab_config(&state).await else { return Ok(Json(json!({ "configured": false }))) };
    let present = Path::new(&format!("/dev/disk/by-uuid/{}", cfg.uuid)).exists();
    let job: Option<(Option<i64>, String, Option<String>)> =
        sqlx::query_as("SELECT last_run_at, last_status, last_summary FROM backup_jobs WHERE id = ?")
            .bind(cfg.job_id)
            .fetch_optional(&state.db)
            .await?;
    let (last_run, status, summary) = job.unwrap_or((None, "never".into(), None));
    Ok(Json(json!({
        "configured": true, "uuid": cfg.uuid, "present": present, "lastRunAt": last_run,
        "lastStatus": status, "lastSummary": summary, "jobId": cfg.job_id,
        "daysSince": last_run.map(|t| (db::now() - t) / 86_400),
    })))
}

/// `POST /api/insights/grab-and-go/eject` — make it safe to unplug.
pub async fn grab_eject(_user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let Some(cfg) = grab_config(&state).await else { return Err(crate::error::AppError::NotFound) };
    sys::agent()?.action(Op::GrabAndGoEject { uuid: cfg.uuid }).await?;
    Ok(Json(json!({ "ok": true })))
}

/// Starts the copy when the drive is plugged in and the last one is older than a day.
pub fn spawn_grab_watcher(state: AppState) {
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(45)).await;
        loop {
            if let Some(cfg) = grab_config(&state).await
                && Path::new(&format!("/dev/disk/by-uuid/{}", cfg.uuid)).exists()
            {
                let last: Option<(Option<i64>, String)> =
                    sqlx::query_as("SELECT last_run_at, last_status FROM backup_jobs WHERE id = ?")
                        .bind(cfg.job_id)
                        .fetch_optional(&state.db)
                        .await
                        .ok()
                        .flatten();
                let due = match &last {
                    Some((_, s)) if s == "running" => false,
                    Some((Some(t), s)) => db::now() - t > 20 * 3600 || s == "failed",
                    Some((None, _)) => true,
                    None => false,
                };
                if due
                    && let Ok(agent) = sys::agent()
                    && agent.action(Op::GrabAndGoPrepare { uuid: cfg.uuid.clone() }).await.is_ok()
                {
                    // Folders come and go; copy what is irreplaceable today.
                    if let Ok(paths) = serde_json::to_string(&irreplaceable_paths(&state).await) {
                        let _ = sqlx::query("UPDATE backup_jobs SET source_paths = ? WHERE id = ?")
                            .bind(paths)
                            .bind(cfg.job_id)
                            .execute(&state.db)
                            .await;
                    }
                    let _ = super::backups::start_backup(&state, cfg.job_id, "feather", false).await;
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        }
    });
}

// ---------------------------------------------------------------------------
// Failing-disk evacuation
// ---------------------------------------------------------------------------

/// The filesystem source (device or ZFS dataset) holding `path`, from /proc/mounts.
fn mount_source(path: &Path) -> Option<String> {
    let mounts = std::fs::read_to_string("/proc/mounts").ok()?;
    mounts
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            Some((it.next()?.to_string(), it.next()?.replace("\\040", " ")))
        })
        .filter(|(_, at)| path.starts_with(at))
        .max_by_key(|(_, at)| at.len())
        .map(|(src, _)| src)
}

/// True when a disk's SMART data says it is wearing out or failing.
fn disk_failing(s: &feather_core::disks::SmartSummary) -> bool {
    s.health == "failing" || s.health == "warning" || s.passed == Some(false) || s.pending_sectors.unwrap_or(0) > 0 || s.reallocated_sectors.unwrap_or(0) > 8
}

fn owns(disk:&feather_core::disks::Disk, device:&str) -> bool {
    disk.path==device || disk.partitions.iter().any(|p| p.path==device)
}

fn safe_target(bad:&feather_core::disks::Disk, dest:&feather_core::disks::Disk) -> bool {
    dest.path != bad.path && (dest.serial.is_none() || dest.serial!=bad.serial)
        && dest.pool.is_none()
        && dest.smart.as_ref().is_some_and(|s| s.health=="good" && s.passed==Some(true) && !disk_failing(s))
}

pub(super) async fn allow_scrub(state:&AppState,pool:&str) -> ApiResult<()> {
    let active:bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM jobs
        WHERE kind='backup.evacuate' AND state='running')").fetch_one(&state.db).await?;
    let statuses=crate::zfs::parse_pool_status(&sys::run_ok("zpool",["status","-P"],sys::SHORT).await?);
    if active || !statuses.iter().any(|s|s.name==pool && s.state=="ONLINE" && !s.scrubbing()) {
        return Err(crate::error::AppError::Conflict("Storage maintenance is already active or the pool is degraded".into()))
    }
    for disk in super::storage::read_disks().await?.iter().filter(|d|d.pool.as_deref()==Some(pool)) {
        if super::storage::read_smart(state,&disk.path,true).await.as_ref().is_some_and(disk_failing) {
            return Err(crate::error::AppError::Conflict("A pool disk needs recovery before scrubbing".into()))
        }
    }
    Ok(())
}

/// Every 6 hours: when a disk starts failing, back up the irreplaceable
/// folders on it right away and raise a critical alert that says which data
/// is safe elsewhere and which isn't.
pub fn spawn_disk_evacuation(state: AppState) {
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(300)).await;
        loop {
            if let Err(err)=evacuate_once(&state).await {
                tracing::warn!(%err,"could not complete disk health check");
            }
            tokio::time::sleep(std::time::Duration::from_secs(6 * 3600)).await;
        }
    });
}

async fn evacuate_once(state: &AppState) -> ApiResult<()> {
    let _guard = state.lock_stack("__disk_maintenance")?;
    let mut disks = super::storage::read_disks().await?;
    for disk in &mut disks {
        disk.smart = super::storage::read_smart(state, &disk.path, true).await;
    }
    let root = state.cfg.files_root.clone();
    let gallery = gallery_folders(state).await;
    let marks = marks(state).await;
    let r = root.clone();
    let folders = tokio::task::spawn_blocking(move || measured_folders(&r)).await.unwrap_or_default();
    for disk in &disks {
        let Some(smart) = &disk.smart else {continue};
        if !disk_failing(smart) {
            continue;
        }
        let key = format!("evacuated:{}", disk.serial.clone().unwrap_or_else(|| disk.path.clone()));
        let last: i64 = setting_get(&state.db, &key).await?.and_then(|v| v.parse().ok()).unwrap_or(0);
        if db::now() - last < 86_400 {
            continue;
        }
        let parts: Vec<String> = disk.partitions.iter().map(|p| p.path.clone()).chain([disk.path.clone()]).collect();
        let on_disk: Vec<String> = folders
            .iter()
            .filter(|f| classify(f, &gallery, &marks) == Protection::Irreplaceable)
            .filter(|f| {
                let abs = root.join(f.trim_start_matches('/'));
                match mount_source(&abs) {
                    Some(src) => {
                        parts.iter().any(|p| &src == p)
                            || disk.pool.as_ref().is_some_and(|pool| &src == pool || src.starts_with(&format!("{pool}/")))
                    }
                    None => false,
                }
            })
            .cloned()
            .collect();
        let jobs: Vec<(i64,String,String)> = sqlx::query_as(
            "SELECT d.id,d.target,j.source_paths FROM backup_jobs j JOIN backup_destinations d
             ON d.id=j.destination_id WHERE j.enabled=1 AND d.kind IN ('local','usb') ORDER BY d.id")
            .fetch_all(&state.db).await?;
        let mut started = Vec::new();
        let mut uncovered = Vec::new();
        let mut plan = std::collections::BTreeMap::<i64,Vec<String>>::new();
        let mut planned_bytes = std::collections::BTreeMap::<String,u64>::new();
        for folder in &on_disk {
            let path=root.join(folder.trim_start_matches('/'));
            let measured=path.clone();
            let size=tokio::task::spawn_blocking(move||folder_size(&measured).0).await
                .map_err(|e|crate::error::AppError::Internal(e.into()))?;
            let mut covered=false;
            for (id,repo,paths) in &jobs {
                let sources=serde_json::from_str::<Vec<String>>(paths).unwrap_or_default();
                if !sources.iter().any(|s|path.starts_with(s)) { continue }
                let Ok(target)=std::fs::canonicalize(repo) else {continue};
                if target!=Path::new(repo) || target.starts_with(&path) {continue}
                let Some(device)=mount_source(&target) else {continue};
                let Some(dest)=disks.iter().find(|d|owns(d,&device)) else {continue};
                if !safe_target(disk,dest) {continue}
                // Two repository paths can share the same filesystem.
                let allocated = planned_bytes.entry(device).or_default();
                let required = allocated.saturating_add(size);
                if feather_core::durable::reserve(&target,required).is_err() {continue}
                *allocated = required;
                plan.entry(*id).or_default().push(path.to_string_lossy().into_owned());
                covered=true;
                break;
            }
            if !covered { uncovered.push(folder.clone()); }
        }
        if !plan.is_empty() && let Some(pool)=&disk.pool {
            let statuses=sys::run_ok("zpool",["status","-P"],sys::SHORT).await?;
            if crate::zfs::parse_pool_status(&statuses).iter().any(|s|s.name==*pool &&
                s.scan.as_deref().is_some_and(|line|line.starts_with("scrub in progress"))) {
                sys::run_ok("zpool",["scrub","-s",pool],sys::SHORT).await?;
            }
        }
        for (id,paths) in plan {
            match super::backups::evacuate(state,id,paths.clone()).await {
                Ok(job)=>started.push(job),
                Err(_)=>uncovered.extend(paths),
            }
        }
        let name = disk.model.clone().unwrap_or_else(|| disk.name.clone());
        let mut detail = format!("{name} ({}) reports problems: {}.", disk.path, smart.messages.join("; "));
        if on_disk.is_empty() {
            detail.push_str(" None of your irreplaceable folders are on it.");
        } else {
            detail.push_str(&format!(" Irreplaceable folders on it: {}.", on_disk.join(", ")));
            if !started.is_empty() {
                detail.push_str(&format!(" Feather started {} backup(s) to copy them elsewhere now.", started.len()));
            }
            if !uncovered.is_empty() {
                detail.push_str(&format!(" No backup covers {}: copy them off this disk as soon as you can.", uncovered.join(", ")));
            }
        }
        let severity = if uncovered.is_empty() { "warning" } else { "critical" };
        super::pulse::emit_event(state, severity, "storage", &format!("Disk {name} is failing"), Some(&detail), 86_400).await;
        if uncovered.is_empty() && started.is_empty() {
            setting_set(&state.db, &key, &db::now().to_string()).await?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Share receipts
// ---------------------------------------------------------------------------

/// The visitor's address: the first X-Forwarded-For hop (remote access goes
/// through a proxy) or nothing when unknown.
fn visitor_ip(headers: &axum::http::HeaderMap) -> Option<String> {
    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .map(|s| s.trim().to_string())
        .filter(|s| s.parse::<std::net::IpAddr>().is_ok())
}

/// Notes one open or download of a share link.
pub async fn record_receipt(state: &AppState, kind: &str, share_id: i64, headers: &axum::http::HeaderMap, action: &str) {
    let agent = headers.get("user-agent").and_then(|v| v.to_str().ok()).map(|a| a.chars().take(200).collect::<String>());
    let _ = sqlx::query("INSERT INTO share_receipts (share_kind, share_id, ts, ip, agent, action) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(kind)
        .bind(share_id)
        .bind(db::now())
        .bind(visitor_ip(headers))
        .bind(agent)
        .bind(action)
        .execute(&state.db)
        .await;
}

#[derive(Deserialize)]
pub struct ReceiptQuery {
    kind: String,
    id: i64,
}

/// `GET /api/insights/share-receipts?kind=files|gallery&id=` — every open and download.
pub async fn share_receipts(user: AuthUser, State(state): State<AppState>, axum::extract::Query(q): axum::extract::Query<ReceiptQuery>) -> ApiResult<Json<Value>> {
    // Only the owner of the link (or an admin) sees who opened it.
    let mine = match q.kind.as_str() {
        "files" => sqlx::query_scalar::<_, Option<String>>("SELECT created_by FROM file_share_links WHERE id = ?")
            .bind(q.id)
            .fetch_optional(&state.db)
            .await?
            .flatten()
            .is_some_and(|u| u == user.username),
        "gallery" => sqlx::query_scalar::<_, i64>("SELECT owner_id FROM media_shares WHERE id = ?")
            .bind(q.id)
            .fetch_optional(&state.db)
            .await?
            .is_some_and(|o| o == user.id),
        _ => false,
    };
    if !mine && user.role != "admin" {
        return Err(crate::error::AppError::NotFound);
    }
    let rows: Vec<(i64, Option<String>, Option<String>, String)> =
        sqlx::query_as("SELECT ts, ip, agent, action FROM share_receipts WHERE share_kind = ? AND share_id = ? ORDER BY ts DESC LIMIT 200")
            .bind(&q.kind)
            .bind(q.id)
            .fetch_all(&state.db)
            .await?;
    let people: std::collections::HashSet<String> = rows.iter().map(|r| format!("{:?}{:?}", r.1, r.2)).collect();
    Ok(Json(json!({
        "count": rows.len(),
        "visitors": people.len(),
        "receipts": rows.into_iter().map(|(ts, ip, agent, action)| json!({ "ts": ts, "ip": ip, "agent": agent, "action": action })).collect::<Vec<_>>(),
    })))
}

// ---------------------------------------------------------------------------
// Internet watchdog
// ---------------------------------------------------------------------------

/// One check: can the server open a connection to two well-known public
/// resolvers (Cloudflare 1.1.1.1, Quad9 9.9.9.9) and resolve a name?
async fn probe_internet() -> (bool, Option<i64>, bool) {
    let mut best: Option<i64> = None;
    for addr in ["1.1.1.1:443", "9.9.9.9:443"] {
        let start = std::time::Instant::now();
        if let Ok(Ok(_)) = tokio::time::timeout(std::time::Duration::from_secs(3), tokio::net::TcpStream::connect(addr)).await {
            let ms = start.elapsed().as_millis() as i64;
            best = Some(best.map_or(ms, |b| b.min(ms)));
        }
    }
    let dns = match tokio::time::timeout(std::time::Duration::from_secs(3), tokio::net::lookup_host("one.one.one.one:443")).await {
        Ok(Ok(mut it)) => it.next().is_some(),
        _ => false,
    };
    (best.is_some(), best, dns)
}

/// Outages: runs of failed checks, as (start, end, minutes).
pub fn outages(checks: &[(i64, bool)]) -> Vec<(i64, i64, i64)> {
    let mut out = Vec::new();
    let mut start: Option<i64> = None;
    let mut last_bad = 0;
    for &(ts, ok) in checks {
        match (ok, start) {
            (false, None) => {
                start = Some(ts);
                last_bad = ts;
            }
            (false, Some(_)) => last_bad = ts,
            (true, Some(s)) => {
                out.push((s, ts, ((ts - s) as f64 / 60.0).round().max(1.0) as i64));
                start = None;
            }
            (true, None) => {}
        }
    }
    if let Some(s) = start {
        out.push((s, last_bad + 60, ((last_bad + 60 - s) as f64 / 60.0).round().max(1.0) as i64));
    }
    out
}

async fn speed_test(state: &AppState) {
    let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(60)).build();
    let Ok(client) = client else { return };
    let mut down = None;
    let mut up = None;
    let mut error = None;
    let start = std::time::Instant::now();
    match client.get("https://speed.cloudflare.com/__down?bytes=25000000").send().await {
        Ok(r) => match r.bytes().await {
            Ok(b) => down = Some(b.len() as f64 * 8.0 / start.elapsed().as_secs_f64() / 1_000_000.0),
            Err(e) => error = Some(e.to_string()),
        },
        Err(e) => error = Some(e.to_string()),
    }
    let body = vec![0u8; 10_000_000];
    let start = std::time::Instant::now();
    if let Ok(r) = client.post("https://speed.cloudflare.com/__up").body(body).send().await
        && r.status().is_success()
    {
        up = Some(10_000_000f64 * 8.0 / start.elapsed().as_secs_f64() / 1_000_000.0);
    }
    let _ = sqlx::query("INSERT OR REPLACE INTO speed_tests (ts, down_mbps, up_mbps, server, error) VALUES (?, ?, ?, 'speed.cloudflare.com', ?)")
        .bind(db::now())
        .bind(down)
        .bind(up)
        .bind(error)
        .execute(&state.db)
        .await;
}

pub fn spawn_internet_watchdog(state: AppState) {
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        let mut n: u64 = 0;
        loop {
            let (ok, latency, dns) = probe_internet().await;
            let _ = sqlx::query("INSERT OR REPLACE INTO internet_checks (ts, ok, latency_ms, dns_ok) VALUES (?, ?, ?, ?)")
                .bind(db::now())
                .bind(ok)
                .bind(latency)
                .bind(dns)
                .execute(&state.db)
                .await;
            if n % 60 == 0 {
                let _ = sqlx::query("DELETE FROM internet_checks WHERE ts < ?").bind(db::now() - 90 * 86_400).execute(&state.db).await;
                // Optional nightly speed test (off by default), between 03:00 and 04:00 UTC.
                let on = setting_get(&state.db, "speed_test").await.ok().flatten().as_deref() == Some("1");
                let last: Option<i64> = sqlx::query_scalar("SELECT MAX(ts) FROM speed_tests").fetch_one(&state.db).await.unwrap_or(None);
                let hour = (db::now() % 86_400) / 3600;
                if on && ok && hour == 3 && last.is_none_or(|l| db::now() - l > 20 * 3600) {
                    speed_test(&state).await;
                }
            }
            n += 1;
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        }
    });
}

/// `GET /api/insights/internet` — the last 7 days: uptime, outages, latency, speed tests.
pub async fn internet(_user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let since = db::now() - 7 * 86_400;
    let checks: Vec<(i64, bool, Option<i64>)> = sqlx::query_as("SELECT ts, ok, latency_ms FROM internet_checks WHERE ts >= ? ORDER BY ts")
        .bind(since)
        .fetch_all(&state.db)
        .await?;
    let total = checks.len();
    let good = checks.iter().filter(|c| c.1).count();
    let lat: Vec<i64> = checks.iter().filter_map(|c| c.2).collect();
    let outs = outages(&checks.iter().map(|c| (c.0, c.1)).collect::<Vec<_>>());
    type SpeedRow = (i64, Option<f64>, Option<f64>, Option<String>);
    let tests: Vec<SpeedRow> =
        sqlx::query_as("SELECT ts, down_mbps, up_mbps, error FROM speed_tests ORDER BY ts DESC LIMIT 14").fetch_all(&state.db).await?;
    let latest = checks.last().map(|c| json!({ "ts": c.0, "ok": c.1, "latencyMs": c.2 }));
    Ok(Json(json!({
        "checks": total,
        "uptimePercent": if total > 0 { Some(good as f64 * 100.0 / total as f64) } else { None },
        "avgLatencyMs": if lat.is_empty() { None } else { Some(lat.iter().sum::<i64>() / lat.len() as i64) },
        "outages": outs.iter().rev().map(|(s, e, m)| json!({ "start": s, "end": e, "minutes": m })).collect::<Vec<_>>(),
        "latest": latest,
        "speedTest": setting_get(&state.db, "speed_test").await?.as_deref() == Some("1"),
        "speedTests": tests.into_iter().map(|(ts, d, u, err)| json!({ "ts": ts, "downMbps": d, "upMbps": u, "error": err })).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
pub struct InternetSettings {
    speed_test: bool,
}

/// `PUT /api/insights/internet` — the nightly speed test on or off.
pub async fn internet_settings(user: AuthUser, State(state): State<AppState>, Json(s): Json<InternetSettings>) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    setting_set(&state.db, "speed_test", if s.speed_test { "1" } else { "0" }).await?;
    Ok(Json(json!({ "speedTest": s.speed_test })))
}

/// `GET /api/insights/internet/report` — a plain-text report for your internet provider.
pub async fn internet_report(user: AuthUser, State(state): State<AppState>) -> ApiResult<([(axum::http::HeaderName, &'static str); 2], String)> {
    let v = internet(user, State(state)).await?.0;
    let fmt = |t: i64| {
        time::OffsetDateTime::from_unix_timestamp(t)
            .map(|d| format!("{:04}-{:02}-{:02} {:02}:{:02} UTC", d.year(), u8::from(d.month()), d.day(), d.hour(), d.minute()))
            .unwrap_or_default()
    };
    let mut out = String::from("Internet connection report (last 7 days)\n========================================\n\n");
    out.push_str("Measured by a home server checking its connection once a minute\n(TCP connection to 1.1.1.1 and 9.9.9.9 port 443).\n\n");
    if let Some(u) = v["uptimePercent"].as_f64() {
        out.push_str(&format!("Checks: {}\nReachable: {u:.2}% of checks\n", v["checks"]));
    }
    if let Some(l) = v["avgLatencyMs"].as_i64() {
        out.push_str(&format!("Average connection time: {l} ms\n"));
    }
    let outs = v["outages"].as_array().cloned().unwrap_or_default();
    out.push_str(&format!("\nOutages: {}\n", outs.len()));
    for o in &outs {
        out.push_str(&format!("  {} to {}  ({} min)\n", fmt(o["start"].as_i64().unwrap_or(0)), fmt(o["end"].as_i64().unwrap_or(0)), o["minutes"]));
    }
    let tests = v["speedTests"].as_array().cloned().unwrap_or_default();
    if !tests.is_empty() {
        out.push_str("\nNightly speed tests (speed.cloudflare.com):\n");
        for t in &tests {
            out.push_str(&format!(
                "  {}  down {} Mbit/s, up {} Mbit/s\n",
                fmt(t["ts"].as_i64().unwrap_or(0)),
                t["downMbps"].as_f64().map_or("—".into(), |d| format!("{d:.0}")),
                t["upMbps"].as_f64().map_or("—".into(), |d| format!("{d:.0}"))
            ));
        }
    }
    Ok((
        [(axum::http::header::CONTENT_TYPE, "text/plain; charset=utf-8"), (axum::http::header::CONTENT_DISPOSITION, "attachment; filename=\"internet-report.txt\"")],
        out,
    ))
}

#[cfg(test)]
mod internet_tests {
    use super::outages;

    #[test]
    fn groups_outages() {
        let c = vec![(0, true), (60, false), (120, false), (180, true), (240, true), (300, false)];
        let o = outages(&c);
        assert_eq!(o, vec![(60, 180, 2), (300, 360, 1)]);
    }
}
