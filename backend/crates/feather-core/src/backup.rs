//! Feather Time restic backup engine (M5).
//!
//! Security invariants:
//! - Repository passphrases are written ONLY to root-owned 0600 keyfiles inside
//!   the agent's private state directory (`<state_dir>/backup-keys/<key_id>.key`).
//! - Passphrases are passed to `restic` via `RESTIC_PASSWORD_FILE` (never CLI args).
//! - All source paths are confined to `/DATA` or `/var/lib/featheros`.
//! - All invocations use argv arrays, never a shell.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    sync::mpsc,
};

use crate::{CoreError, protocol::Event};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ResticSnapshot {
    pub id: String,
    pub short_id: String,
    pub time: String,
    pub hostname: Option<String>,
    pub paths: Vec<String>,
}

pub fn validate_key_id(id: &str) -> Result<(), CoreError> {
    if (4..=64).contains(&id.len())
        && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        Ok(())
    } else {
        Err(CoreError::bad("invalid backup key identifier"))
    }
}

pub fn validate_target(kind: &str, target: &str) -> Result<(), CoreError> {
    let t = target.trim();
    if t.is_empty() || t.len() > 512 || t.chars().any(|c| c.is_control() || matches!(c, ';' | '`' | '$')) {
        return Err(CoreError::bad("invalid backup destination target"));
    }
    match kind {
        "local" | "usb" => {
            crate::volumes::require(Path::new(t),false).map_err(|e| CoreError::unavailable(e.to_string()))?;
            if !t.starts_with('/') || t.split('/').any(|p| p == "..") {
                return Err(CoreError::bad("local/USB target must be an absolute path without `..`"));
            }
            if !(t.starts_with("/DATA/") || t.starts_with("/mnt/") || t.starts_with("/media/")) {
                return Err(CoreError::forbidden("local/USB repositories must live under /DATA/, /mnt/, or /media/"));
            }
            Ok(())
        }
        "sftp" => {
            if !t.starts_with("sftp:") {
                return Err(CoreError::bad("SFTP repository must start with `sftp:` (e.g. sftp:user@host:/srv/backups)"));
            }
            Ok(())
        }
        "s3" => {
            if !t.starts_with("s3:") {
                return Err(CoreError::bad("S3 repository must start with `s3:` (e.g. s3:https://s3.example.com/bucket)"));
            }
            Ok(())
        }
        "feather" => {
            if !(t.starts_with("rest:https://") || t.starts_with("rest:http://")) {
                return Err(CoreError::bad("Feather peer repository must start with `rest:https://` or `rest:http://`"));
            }
            Ok(())
        }
        _ => Err(CoreError::bad("destination kind must be local, usb, sftp, s3, or feather")),
    }
}

pub fn validate_source_paths(paths: &[String]) -> Result<(), CoreError> {
    if paths.is_empty() || paths.len() > 64 {
        return Err(CoreError::bad("select between 1 and 64 source paths"));
    }
    for p in paths {
        let s = p.trim();
        if !s.starts_with('/') || s.split('/').any(|part| part == "..") || s.chars().any(char::is_control) {
            return Err(CoreError::bad(format!("invalid source path `{s}`")));
        }
        if !(s == "/DATA" || s.starts_with("/DATA/") || s == "/var/lib/featheros" || s.starts_with("/var/lib/featheros/")) {
            return Err(CoreError::forbidden(format!(
                "backup source `{s}` must be inside /DATA or /var/lib/featheros"
            )));
        }
    }
    Ok(())
}

pub fn validate_snapshot_id(id: &str) -> Result<(), CoreError> {
    let s = id.trim();
    if s == "latest" || ((8..=64).contains(&s.len()) && s.chars().all(|c| c.is_ascii_hexdigit())) {
        Ok(())
    } else {
        Err(CoreError::bad("invalid snapshot id"))
    }
}

fn keyfile_path(state_dir: &Path, key_id: &str) -> Result<PathBuf, CoreError> {
    validate_key_id(key_id)?;
    Ok(state_dir.join("backup-keys").join(format!("{key_id}.key")))
}

async fn save_keyfile(state_dir: &Path, key_id: &str, password: &str) -> Result<PathBuf, CoreError> {
    if password.len() < 8 {
        return Err(CoreError::bad("repository encryption passphrase must be at least 8 characters"));
    }
    let path = keyfile_path(state_dir, key_id)?;
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| CoreError::internal(format!("create backup-keys dir: {e}")))?;
    }
    crate::durable::replace(&path, format!("{password}\n").as_bytes())
        .await
        .map_err(|e| CoreError::internal(format!("write keyfile: {e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(path)
}

pub async fn init_repo(
    state_dir: &Path,
    key_id: &str,
    kind: &str,
    target: &str,
    password: &str,
) -> Result<String, CoreError> {
    validate_target(kind, target)?;
    if kind == "usb" && cfg!(target_os = "linux") {
        recover(state_dir, key_id, kind, target, serde_json::json!({"op":"mount","kind":kind})).await?;
    }
    let kf = save_keyfile(state_dir, key_id, password).await?;

    if cfg!(not(target_os = "linux")) {
        return Err(CoreError::unavailable(
            "keyfile saved, but `restic init` requires Linux with `restic` installed",
        ));
    }

    let out = run_restic_capture(target, &kf, &["init"], Duration::from_secs(30)).await?;
    if out.0 == 0 || out.2.contains("already initialized") || out.2.contains("config file already exists") {
        Ok("Repository initialized and encrypted.".into())
    } else {
        Err(CoreError::internal(format!("restic init failed: {}", out.2.trim())))
    }
}

/// Use the system Python already shipped on all installation paths. The
/// program is compiled into the agent. No commands or script paths come
/// from the daemon, and repository secrets stay out of argv and reports.
pub async fn recover(
    state_dir: &Path, key_id: &str, kind: &str, target: &str, job: Value,
) -> Result<Value, CoreError> {
    use tokio::io::AsyncWriteExt;
    validate_target(kind, target)?;
    let key = keyfile_path(state_dir, key_id)?;
    if !cfg!(target_os = "linux") {
        return Err(CoreError::unavailable("recovery requires Linux"));
    }
    let mut child = Command::new("/usr/bin/python3")
        .args(["-I", "-c", include_str!("recovery.py")])
        .env("RESTIC_REPOSITORY", target)
        .env("RESTIC_PASSWORD_FILE", key)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .kill_on_drop(true).spawn().map_err(|e| CoreError::internal(e.to_string()))?;
    child.stdin.take().unwrap().write_all(job.to_string().as_bytes()).await
        .map_err(|e| CoreError::internal(e.to_string()))?;
    let output = child.wait_with_output().await.map_err(|e| CoreError::internal(e.to_string()))?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        let message = error.lines().last().filter(|s| s.starts_with("Recovery operation failed: "))
            .unwrap_or("Recovery process failed");
        return Err(CoreError::internal(message));
    }
    serde_json::from_slice(&output.stdout).map_err(|_| CoreError::internal("invalid recovery evidence"))
}

pub async fn verify_repo_stream(
    state_dir: &Path,
    key_id: &str,
    kind: &str,
    target: &str,
    subset_percent: u8,
    tx: &mpsc::Sender<Event>,
) -> Result<i32, CoreError> {
    validate_target(kind, target)?;
    let kf = keyfile_path(state_dir, key_id)?;
    if !kf.exists() {
        return Err(CoreError::bad("encryption keyfile for this destination was not found"));
    }
    if cfg!(not(target_os = "linux")) {
        return Err(CoreError::unavailable("restic verify requires Linux with `restic` installed"));
    }
    let pct = subset_percent.clamp(1, 100);
    let args = vec!["check".into(), format!("--read-data-subset={pct}%")];
    stream_restic(target, &kf, &args, tx).await
}

#[allow(clippy::too_many_arguments)]
pub async fn restore_snapshot_stream(
    state_dir: &Path,
    key_id: &str,
    kind: &str,
    target: &str,
    snapshot_id: &str,
    target_dir: &str,
    tx: &mpsc::Sender<Event>,
) -> Result<i32, CoreError> {
    validate_target(kind, target)?;
    validate_snapshot_id(snapshot_id)?;
    validate_source_paths(&[target_dir.to_owned()])?;
    let kf = keyfile_path(state_dir, key_id)?;
    if !kf.exists() {
        return Err(CoreError::bad("encryption keyfile for this destination was not found"));
    }
    if cfg!(not(target_os = "linux")) {
        return Err(CoreError::unavailable("restic restore requires Linux with `restic` installed"));
    }

    let dest = create_restore_target(target_dir).await?;
    let args = vec!["restore".into(), snapshot_id.into(), "--target".into(), dest, "--verify".into()];
    stream_restic(target, &kf, &args, tx).await
}

async fn create_restore_target(target: &str) -> Result<String, CoreError> {
    let folder = Path::new(target);
    crate::volumes::require(folder,false).map_err(|e|CoreError::unavailable(e.to_string()))?;
    let valid = target.starts_with("/DATA/") && target.split('/').skip(1)
        .all(|part| !part.is_empty() && part != "." && part != "..");
    if !valid {
        return Err(CoreError::bad("restore into a new folder below /DATA"));
    }
    let parent = folder.parent().ok_or_else(|| CoreError::bad("restore folder needs an existing parent"))?;
    let canonical_parent = tokio::fs::canonicalize(parent).await
        .map_err(|_| CoreError::bad("restore folder needs an existing parent"))?;
    if canonical_parent != parent {
        return Err(CoreError::forbidden("the restore folder must not use symbolic links"));
    }
    tokio::fs::create_dir(folder).await.map_err(|err| match err.kind() {
        std::io::ErrorKind::AlreadyExists => CoreError::conflict("restore folder already exists, choose a new folder"),
        _ => CoreError::internal(format!("could not create restore folder: {err}")),
    })?;
    Ok(target.into())
}

pub async fn list_snapshots(
    state_dir: &Path,
    key_id: &str,
    kind: &str,
    target: &str,
) -> Result<Vec<ResticSnapshot>, CoreError> {
    validate_target(kind, target)?;
    let kf = keyfile_path(state_dir, key_id)?;
    if !kf.exists() {
        return Err(CoreError::bad("encryption keyfile not found"));
    }
    if cfg!(not(target_os = "linux")) {
        return Err(CoreError::unavailable("restic snapshots requires Linux with `restic` installed"));
    }
    let (code, stdout, stderr) = run_restic_capture(target, &kf, &["snapshots", "--json"], Duration::from_secs(20)).await?;
    if code != 0 {
        return Err(CoreError::internal(format!("restic snapshots failed: {}", stderr.trim())));
    }
    parse_restic_snapshots(&stdout).map_err(CoreError::internal)
}

pub fn parse_restic_snapshots(json_str: &str) -> Result<Vec<ResticSnapshot>, String> {
    let trimmed = json_str.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return Ok(Vec::new());
    }
    let arr: Vec<Value> = serde_json::from_str(trimmed).map_err(|e| format!("parse restic snapshots: {e}"))?;
    let mut out = Vec::new();
    for item in arr {
        let id = item.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
        let short_id = item
            .get("short_id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| id.chars().take(8).collect());
        let time = item.get("time").and_then(Value::as_str).unwrap_or_default().to_owned();
        let hostname = item.get("hostname").and_then(Value::as_str).map(str::to_owned);
        let paths = item
            .get("paths")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
            .unwrap_or_default();
        if !id.is_empty() {
            out.push(ResticSnapshot { id, short_id, time, hostname, paths });
        }
    }
    Ok(out)
}

async fn run_restic_capture(
    repo: &str,
    keyfile: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<(i32, String, String), CoreError> {
    let mut cmd = Command::new("restic");
    cmd.args(args)
        .env("RESTIC_REPOSITORY", repo)
        .env("RESTIC_PASSWORD_FILE", keyfile)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = cmd.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            CoreError::unavailable("`restic` is not installed on this server")
        } else {
            CoreError::internal(format!("failed to spawn restic: {e}"))
        }
    })?;
    let out = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| CoreError::internal("restic command timed out"))?
        .map_err(|e| CoreError::internal(format!("restic I/O error: {e}")))?;
    Ok((
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    ))
}

async fn stream_restic(
    repo: &str,
    keyfile: &Path,
    args: &[String],
    tx: &mpsc::Sender<Event>,
) -> Result<i32, CoreError> {
    let mut cmd = Command::new("restic");
    cmd.args(args)
        .env("RESTIC_REPOSITORY", repo)
        .env("RESTIC_PASSWORD_FILE", keyfile)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            CoreError::unavailable("`restic` is not installed on this server")
        } else {
            CoreError::internal(format!("failed to spawn restic: {e}"))
        }
    })?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let tx_out = tx.clone();
    let t1 = tokio::spawn(async move {
        if let Some(s) = stdout {
            let mut lines = BufReader::new(s).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let _ = tx_out.send(Event::Line { stream: "stdout".into(), text: line }).await;
            }
        }
    });
    let tx_err = tx.clone();
    let t2 = tokio::spawn(async move {
        if let Some(s) = stderr {
            let mut lines = BufReader::new(s).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let _ = tx_err.send(Event::Line { stream: "stderr".into(), text: line }).await;
            }
        }
    });

    let status = child.wait().await.map_err(|e| CoreError::internal(format!("wait restic: {e}")))?;
    let _ = tokio::join!(t1, t2);
    Ok(status.code().unwrap_or(-1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_backup_targets_and_sources() {
        assert!(validate_target("local", "/DATA/Backups/repo").is_ok());
        assert!(validate_target("usb", "/mnt/usb-t7/feather").is_ok());
        assert!(validate_target("sftp", "sftp:backup@nas.local:/tank/feather").is_ok());
        assert!(validate_target("s3", "s3:https://s3.us-west-002.backblazeb2.com/my-bucket").is_ok());
        assert!(validate_target("feather", "rest:https://peer.ts.net:8000/repo").is_ok());

        assert!(validate_target("local", "/etc/shadow").is_err());
        assert!(validate_target("local", "/DATA/../etc").is_err());
        assert!(validate_target("s3", "https://missing-prefix").is_err());

        assert!(validate_source_paths(&["/DATA/Media".into(), "/DATA/AppData".into()]).is_ok());
        assert!(validate_source_paths(&["/etc".into()]).is_err());
        assert!(validate_source_paths(&["/DATA/../root".into()]).is_err());
    }

    #[test]
    fn parses_restic_snapshots_json() {
        let json = r#"[
          {"id":"a1b2c3d4e5f67890","short_id":"a1b2c3d4","time":"2026-12-01T03:12:00Z","hostname":"feather","paths":["/DATA/Gallery"]}
        ]"#;
        let snaps = parse_restic_snapshots(json).unwrap();
        assert_eq!(snaps.len(), 1);
        assert_eq!(snaps[0].short_id, "a1b2c3d4");
        assert_eq!(snaps[0].paths, vec!["/DATA/Gallery"]);
    }
}
