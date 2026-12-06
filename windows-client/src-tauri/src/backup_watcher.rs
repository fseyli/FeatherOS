use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use anyhow::{Context, bail};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;
use walkdir::WalkDir;

use crate::config::WatchFolder;

const MAX_FILE_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncFileEntry {
    pub rel_path: String,
    pub size: u64,
    pub mtime: Option<i64>,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncCheckResponse {
    pub target_root: String,
    pub checked_count: usize,
    pub up_to_date_count: usize,
    pub missing_or_modified: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderSyncReport {
    pub folder_id: String,
    pub target_folder: String,
    pub checked: usize,
    pub uploaded: usize,
    pub skipped: usize,
    pub bytes_uploaded: u64,
    pub error: Option<String>,
    pub finished_at: i64,
}

fn should_skip_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        ".git" | "node_modules" | "thumbs.db" | "desktop.ini" | ".ds_store"
    ) || lower.ends_with(".tmp")
        || lower.ends_with(".part")
        || lower.starts_with("~$")
}

/// Compute streaming SHA-256 hex digest of a file on disk.
pub fn sha256_file(path: &Path) -> anyhow::Result<String> {
    let mut file = std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Scan a local folder into a manifest of `(SyncFileEntry, absolute_path)` pairs.
pub fn scan_local_manifest(root: &Path) -> anyhow::Result<Vec<(SyncFileEntry, PathBuf)>> {
    if !root.is_dir() {
        bail!("folder does not exist: {}", root.display());
    }
    let mut out = Vec::new();
    for entry in WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            e.depth() == 0
                || e.file_name()
                    .to_str()
                    .map(|n| !should_skip_name(n))
                    .unwrap_or(false)
        })
        .flatten()
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.len() > MAX_FILE_BYTES {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(root) else {
            continue;
        };
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if rel_str.is_empty() {
            continue;
        }
        let Ok(sha) = sha256_file(entry.path()) else {
            continue;
        };
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64);
        out.push((
            SyncFileEntry {
                rel_path: rel_str,
                size: meta.len(),
                mtime,
                sha256: sha,
            },
            entry.path().to_path_buf(),
        ));
    }
    Ok(out)
}

/// Run a full SHA-256 deduplicated delta sync for one watched folder against Feather OS.
pub async fn sync_folder_once(
    client: &reqwest::Client,
    base_url: &str,
    token: &str,
    device_id: &str,
    folder: &WatchFolder,
) -> FolderSyncReport {
    let local_root = PathBuf::from(&folder.local_path);
    let now = chrono::Utc::now().timestamp();

    let manifest = match tokio::task::spawn_blocking(move || scan_local_manifest(&local_root)).await {
        Ok(Ok(m)) => m,
        Ok(Err(err)) => {
            return FolderSyncReport {
                folder_id: folder.id.clone(),
                target_folder: folder.target_folder.clone(),
                checked: 0,
                uploaded: 0,
                skipped: 0,
                bytes_uploaded: 0,
                error: Some(err.to_string()),
                finished_at: now,
            };
        }
        Err(err) => {
            return FolderSyncReport {
                folder_id: folder.id.clone(),
                target_folder: folder.target_folder.clone(),
                checked: 0,
                uploaded: 0,
                skipped: 0,
                bytes_uploaded: 0,
                error: Some(err.to_string()),
                finished_at: now,
            };
        }
    };

    if manifest.is_empty() {
        return FolderSyncReport {
            folder_id: folder.id.clone(),
            target_folder: folder.target_folder.clone(),
            checked: 0,
            uploaded: 0,
            skipped: 0,
            bytes_uploaded: 0,
            error: None,
            finished_at: now,
        };
    }

    let check_url = format!("{}/api/v1/sync/check", base_url.trim_end_matches('/'));
    let files_payload: Vec<&SyncFileEntry> = manifest.iter().map(|(e, _)| e).collect();
    let check_resp = client
        .post(&check_url)
        .bearer_auth(token)
        .timeout(Duration::from_secs(30))
        .json(&serde_json::json!({
            "deviceId": device_id,
            "targetFolder": folder.target_folder,
            "files": files_payload,
        }))
        .send()
        .await;

    let check_data = match check_resp {
        Ok(resp) if resp.status().is_success() => match resp.json::<SyncCheckResponse>().await {
            Ok(d) => d,
            Err(err) => {
                return FolderSyncReport {
                    folder_id: folder.id.clone(),
                    target_folder: folder.target_folder.clone(),
                    checked: manifest.len(),
                    uploaded: 0,
                    skipped: 0,
                    bytes_uploaded: 0,
                    error: Some(format!("Invalid sync check response: {err}")),
                    finished_at: now,
                };
            }
        },
        Ok(resp) => {
            return FolderSyncReport {
                folder_id: folder.id.clone(),
                target_folder: folder.target_folder.clone(),
                checked: manifest.len(),
                uploaded: 0,
                skipped: 0,
                bytes_uploaded: 0,
                error: Some(format!("Sync check HTTP {}", resp.status())),
                finished_at: now,
            };
        }
        Err(err) => {
            return FolderSyncReport {
                folder_id: folder.id.clone(),
                target_folder: folder.target_folder.clone(),
                checked: manifest.len(),
                uploaded: 0,
                skipped: 0,
                bytes_uploaded: 0,
                error: Some(format!("Server unreachable: {err}")),
                finished_at: now,
            };
        }
    };

    let by_rel: HashMap<&str, (&SyncFileEntry, &PathBuf)> = manifest
        .iter()
        .map(|(e, p)| (e.rel_path.as_str(), (e, p)))
        .collect();

    let upload_url = format!("{}/api/v1/sync/upload", base_url.trim_end_matches('/'));
    let mut uploaded = 0usize;
    let mut bytes_uploaded = 0u64;
    let mut last_err: Option<String> = None;

    for rel in &check_data.missing_or_modified {
        let Some((entry, abs_path)) = by_rel.get(rel.as_str()) else {
            continue;
        };
        let Ok(bytes) = tokio::fs::read(abs_path).await else {
            continue;
        };
        let len = bytes.len() as u64;
        let res = client
            .post(&upload_url)
            .bearer_auth(token)
            .timeout(Duration::from_secs(120))
            .header("Content-Type", "application/octet-stream")
            .header("X-Device-Id", device_id)
            .header("X-Target-Folder", &folder.target_folder)
            .header("X-Rel-Path", &entry.rel_path)
            .header("X-Sha256", &entry.sha256)
            .body(bytes)
            .send()
            .await;

        match res {
            Ok(r) if r.status().is_success() => {
                uploaded += 1;
                bytes_uploaded += len;
            }
            Ok(r) => {
                last_err = Some(format!("Upload {} failed (HTTP {})", entry.rel_path, r.status()));
            }
            Err(err) => {
                last_err = Some(format!("Upload {} failed: {err}", entry.rel_path));
            }
        }
    }

    FolderSyncReport {
        folder_id: folder.id.clone(),
        target_folder: folder.target_folder.clone(),
        checked: check_data.checked_count,
        uploaded,
        skipped: check_data.up_to_date_count,
        bytes_uploaded,
        error: last_err,
        finished_at: chrono::Utc::now().timestamp(),
    }
}

/// Manages active `notify` filesystem watchers for enabled backup folders.
pub struct BackupWatcherManager {
    watchers: Mutex<HashMap<String, RecommendedWatcher>>,
    tx: mpsc::UnboundedSender<String>,
}

impl BackupWatcherManager {
    pub fn new(tx: mpsc::UnboundedSender<String>) -> Arc<Self> {
        Arc::new(Self {
            watchers: Mutex::new(HashMap::new()),
            tx,
        })
    }

    /// Synchronize active OS watchers with the configured watch folders.
    pub fn refresh(&self, folders: &[WatchFolder]) {
        let mut map = self.watchers.lock().unwrap_or_else(|e| e.into_inner());
        map.clear();
        for f in folders.iter().filter(|f| f.enabled) {
            let folder_id = f.id.clone();
            let tx = self.tx.clone();
            let watcher = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
                if let Ok(ev) = res && !ev.kind.is_access() {
                    let _ = tx.send(folder_id.clone());
                }
            });
            if let Ok(mut w) = watcher {
                let p = Path::new(&f.local_path);
                if p.is_dir() && w.watch(p, RecursiveMode::Recursive).is_ok() {
                    map.insert(f.id.clone(), w);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_folder_skips_temp_files_and_hashes_sha256() {
        let tmp = std::env::temp_dir().join(format!("feather-win-sync-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("sub")).unwrap();
        std::fs::write(tmp.join("hello.txt"), b"feather-sync").unwrap();
        std::fs::write(tmp.join("sub").join("note.md"), b"# hi").unwrap();
        std::fs::write(tmp.join("Thumbs.db"), b"ignore").unwrap();
        std::fs::write(tmp.join("draft.tmp"), b"ignore").unwrap();

        let entries = scan_local_manifest(&tmp).unwrap();
        assert_eq!(entries.len(), 2);
        let rels: Vec<&str> = entries.iter().map(|(e, _)| e.rel_path.as_str()).collect();
        assert!(rels.contains(&"hello.txt"));
        assert!(rels.contains(&"sub/note.md"));
        assert_eq!(entries[0].0.sha256.len(), 64);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
