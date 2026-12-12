use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, bail};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;
use walkdir::WalkDir;

use crate::config::WatchFolder;

const CHUNK_BYTES: usize = 8 * 1024 * 1024;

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
    #[serde(default)]
    pub excluded: Vec<String>,
    #[serde(default)]
    pub failures: Vec<String>,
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

#[derive(Default)]
struct Scan {
    files: Vec<(SyncFileEntry, PathBuf)>,
    excluded: Vec<String>,
    failures: Vec<String>,
}

fn scan_local_manifest(root: &Path) -> anyhow::Result<Scan> {
    if !root.is_dir() {
        bail!("folder does not exist: {}", root.display());
    }
    let mut scan = Scan::default();
    let mut walker = WalkDir::new(root).follow_links(false).into_iter();
    while let Some(item) = walker.next() {
        let entry = match item {
            Ok(entry) => entry,
            Err(err) => {
                scan.failures.push(err.to_string());
                continue;
            }
        };
        if entry.depth() == 0 {
            continue;
        }
        let path = entry.path();
        let rel = path
            .strip_prefix(root)?
            .to_string_lossy()
            .replace('\\', "/");
        if entry.file_name().to_str().is_some_and(should_skip_name) {
            if entry.file_type().is_dir() {
                walker.skip_current_dir();
            }
            scan.excluded.push(rel);
            continue;
        }
        if entry.file_type().is_dir() {
            continue;
        }
        if !entry.file_type().is_file() {
            scan.excluded.push(rel);
            continue;
        }
        let file = (|| -> anyhow::Result<SyncFileEntry> {
            let size = entry.metadata()?.len();
            // A supplied mtime would let the server skip checking the hash.
            Ok(SyncFileEntry {
                rel_path: rel.clone(),
                size,
                mtime: None,
                sha256: sha256_file(path)?,
            })
        })();
        match file {
            Ok(file) => scan.files.push((file, path.to_owned())),
            Err(err) => scan.failures.push(format!("{rel}: {err}")),
        }
    }
    Ok(scan)
}

impl FolderSyncReport {
    pub fn new(folder: &WatchFolder) -> Self {
        Self {
            folder_id: folder.id.clone(),
            target_folder: folder.target_folder.clone(),
            checked: 0,
            uploaded: 0,
            skipped: 0,
            bytes_uploaded: 0,
            error: None,
            finished_at: 0,
            excluded: Vec::new(),
            failures: Vec::new(),
        }
    }

    fn validate(&mut self) {
        if self.error.is_none() {
            self.error = self.failures.first().cloned().or_else(|| {
                (self.uploaded + self.skipped != self.checked)
                    .then(|| "Incomplete sync result".to_owned())
            });
        }
    }
}

impl WatchFolder {
    pub fn begin_attempt(&mut self, now: i64) {
        if let Some(time) = self.last_sync_at.take() {
            self.last_success_at = Some(time);
        }
        self.last_attempt_at = Some(now);
        self.last_result = None;
    }

    pub fn finish_attempt(&mut self, mut report: FolderSyncReport) {
        report.validate();
        if report.error.is_none() {
            self.last_sync_at = Some(report.finished_at);
            self.last_success_at = self.last_sync_at;
            self.files_synced = report.checked as u64;
        }
        self.last_result = Some(report);
    }
}

// The receiver owns the durable offset. Read the prefix too so a changed
// source never promotes a mixture of two versions after a restart.
async fn send_file(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    device: &str,
    folder: &str,
    entry: &SyncFileEntry,
    path: &Path,
) -> anyhow::Result<()> {
    use tokio::io::AsyncReadExt;
    let url = format!("{base}/api/v1/sync/chunk");
    let params = [
        ("deviceId", device),
        ("targetFolder", folder),
        ("relPath", entry.rel_path.as_str()),
        ("transferId", entry.sha256.as_str()),
    ];
    let status = client
        .get(&url)
        .query(&params)
        .bearer_auth(token)
        .timeout(Duration::from_secs(30))
        .send()
        .await?
        .error_for_status()?
        .json::<serde_json::Value>()
        .await?;
    let mut offset = status["received"]
        .as_u64()
        .context("Missing resume offset")?;
    if offset >= entry.size {
        offset = 0;
    }
    let mut input = tokio::fs::File::open(path).await?;
    let before = input.metadata().await?;
    let mut hash = Sha256::new();
    let mut prefix = offset;
    while prefix > 0 {
        let n = prefix.min(CHUNK_BYTES as u64) as usize;
        let mut bytes = vec![0; n];
        input.read_exact(&mut bytes).await?;
        hash.update(&bytes);
        prefix -= n as u64;
    }
    loop {
        let n = (entry.size - offset).min(CHUNK_BYTES as u64) as usize;
        let mut bytes = vec![0; n];
        input.read_exact(&mut bytes).await?;
        hash.update(&bytes);
        let next = offset + n as u64;
        let last = next == entry.size;
        if last
            && (input.read(&mut [0]).await? != 0
                || hex::encode(hash.clone().finalize()) != entry.sha256
                || tokio::fs::metadata(path).await?.modified()? != before.modified()?)
        {
            bail!("File changed during backup");
        }
        let receipt = client
            .put(&url)
            .query(&params)
            .query(&[("offset", offset), ("total", entry.size)])
            .query(&[("sha256", &entry.sha256)])
            .bearer_auth(token)
            .timeout(Duration::from_secs(600))
            .body(bytes)
            .send()
            .await?
            .error_for_status()?
            .json::<serde_json::Value>()
            .await?;
        if receipt["received"] != next
            || receipt["done"] != last
            || (last && receipt["sha256"] != entry.sha256)
        {
            bail!("Invalid upload receipt");
        }
        if last {
            return Ok(());
        }
        offset = next;
    }
}

pub async fn sync_folder_once(
    client: &reqwest::Client,
    base_url: &str,
    token: &str,
    device_id: &str,
    folder: &WatchFolder,
) -> FolderSyncReport {
    let mut report = FolderSyncReport::new(folder);
    let result = async {
        let root = PathBuf::from(&folder.local_path);
        let scan = tokio::task::spawn_blocking(move || scan_local_manifest(&root)).await??;
        report.excluded = scan.excluded;
        report.failures = scan.failures;
        report.checked = scan.files.len();
        let base = base_url.trim_end_matches('/');
        for batch in scan.files.chunks(64) {
            let files: Vec<_> = batch.iter().map(|(file, _)| file).collect();
            let check = client
                .post(format!("{base}/api/v1/sync/check"))
                .bearer_auth(token)
                .timeout(Duration::from_secs(900))
                .json(&serde_json::json!({
                    "deviceId": device_id,
                    "targetFolder": folder.target_folder,
                    "files": files,
                }))
                .send()
                .await?
                .error_for_status()?
                .json::<SyncCheckResponse>()
                .await?;
            let mut pending: HashMap<_, _> = batch
                .iter()
                .map(|(e, p)| (e.rel_path.as_str(), (e, p)))
                .collect();
            if check.checked_count != batch.len()
                || check
                    .up_to_date_count
                    .checked_add(check.missing_or_modified.len())
                    != Some(batch.len())
            {
                bail!("Incomplete sync check response");
            }
            report.skipped += check.up_to_date_count;
            for rel in check.missing_or_modified {
                let (entry, path) = pending
                    .remove(rel.as_str())
                    .context("Invalid sync check path")?;
                let upload = send_file(
                    client,
                    base,
                    token,
                    device_id,
                    &folder.target_folder,
                    entry,
                    path,
                )
                .await;
                match upload {
                    Ok(()) => {
                        report.uploaded += 1;
                        report.bytes_uploaded += entry.size;
                    }
                    Err(err) => report.failures.push(format!("{rel}: {err}")),
                }
            }
        }
        Ok::<_, anyhow::Error>(())
    }
    .await;
    report.error = result.err().map(|err| err.to_string());
    report.finished_at = chrono::Utc::now().timestamp();
    report.validate();
    report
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
                if let Ok(ev) = res
                    && !ev.kind.is_access()
                {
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

    #[tokio::test]
    #[ignore = "requires a disposable daemon and FEATHER_TEST_BASE/TOKEN"]
    async fn backup_round_trip() {
        let base = std::env::var("FEATHER_TEST_BASE").unwrap();
        let token = std::env::var("FEATHER_TEST_TOKEN").unwrap();
        let root = std::env::temp_dir().join(format!("feather-round-trip-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let folder: WatchFolder = serde_json::from_value(serde_json::json!({
            "id":"test","localPath":root,"targetFolder":"docs","enabled":true,
            "lastSyncAt":null,"filesSynced":0
        }))
        .unwrap();
        let client = reqwest::Client::new();
        let sync = || sync_folder_once(&client, &base, &token, "pc-test", &folder);
        std::fs::write(root.join("file.txt"), b"hello").unwrap();
        std::fs::write(root.join("empty"), b"").unwrap();
        let first = sync().await;
        assert!(first.error.is_none(), "{first:?}");
        assert_eq!(first.uploaded, 2);
        let second = sync().await;
        assert_eq!(second.skipped, 2);
        assert_eq!(second.uploaded, 0);
        std::fs::write(root.join("file.txt"), b"world").unwrap();
        let third = sync().await;
        assert_eq!(third.uploaded, 1);
        assert_eq!(third.skipped, 1);
        let last = sync_folder_once(&client, &base, "invalid", "pc-test", &folder).await;
        assert!(last.error.is_some());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    #[ignore = "requires os-builder/tests/companion.py"]
    async fn large_restart() {
        let base = std::env::var("FEATHER_TEST_BASE").unwrap();
        let token = std::env::var("FEATHER_TEST_TOKEN").unwrap();
        let root = std::env::var("FEATHER_TEST_LARGE").unwrap();
        let folder: WatchFolder = serde_json::from_value(serde_json::json!({
            "id":"large","localPath":root,"targetFolder":"archive","enabled":true,
            "lastSyncAt":null,"filesSynced":0
        }))
        .unwrap();
        let client = reqwest::Client::new();
        let result = sync_folder_once(&client, &base, &token, "pc-test", &folder).await;
        assert_eq!(result.uploaded, 3, "{result:?}");
        assert_eq!(result.failures.len(), 1, "{result:?}");
        assert!(result.failures[0].contains("unreadable"));
        let source = Path::new(&root).join("changing");
        std::fs::write(&source, b"new").unwrap();
        let old = SyncFileEntry {
            rel_path: "changing".into(),
            size: 3,
            mtime: None,
            sha256: hex::encode(Sha256::digest(b"old")),
        };
        assert!(
            send_file(&client, &base, &token, "pc-test", "archive", &old, &source)
                .await
                .is_err()
        );
    }

    #[test]
    fn attempted_is_not_completed() {
        let mut folder: WatchFolder = serde_json::from_value(serde_json::json!({
            "id":"test","localPath":"docs","targetFolder":"docs","enabled":true,
            "lastSyncAt":10,"filesSynced":5
        }))
        .unwrap();
        folder.begin_attempt(20);
        assert_eq!(folder.last_sync_at, None);
        let mut report = FolderSyncReport::new(&folder);
        report.checked = 2;
        report.uploaded = 1;
        report.finished_at = 21;
        folder.finish_attempt(report);
        let restored: WatchFolder =
            serde_json::from_str(&serde_json::to_string(&folder).unwrap()).unwrap();
        assert_eq!(restored.last_success_at, Some(10));
        assert_eq!(restored.last_sync_at, None);
        assert_eq!(restored.files_synced, 5);
        assert!(restored.last_result.unwrap().error.is_some());
        folder.begin_attempt(30);
        let mut report = FolderSyncReport::new(&folder);
        report.checked = 2;
        report.skipped = 2;
        report.finished_at = 31;
        folder.finish_attempt(report);
        assert_eq!(folder.last_success_at, Some(31));
        assert_eq!(folder.last_sync_at, Some(31));
        assert_eq!(folder.files_synced, 2);
    }

    #[test]
    fn scans_folder_skips_temp_files_and_hashes_sha256() {
        let tmp =
            std::env::temp_dir().join(format!("feather-win-sync-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("sub")).unwrap();
        std::fs::write(tmp.join("hello.txt"), b"feather-sync").unwrap();
        std::fs::write(tmp.join("sub").join("note.md"), b"# hi").unwrap();
        std::fs::write(tmp.join("Thumbs.db"), b"ignore").unwrap();
        std::fs::write(tmp.join("draft.tmp"), b"ignore").unwrap();

        let large = std::fs::File::create(tmp.join("movie.mp4")).unwrap();
        large.set_len(128 * 1024 * 1024 + 1).unwrap();
        let scan = scan_local_manifest(&tmp).unwrap();
        assert_eq!(scan.excluded.len(), 2);
        assert!(scan.failures.is_empty());
        let entries = scan.files;
        assert_eq!(entries.len(), 3);
        let rels: Vec<&str> = entries.iter().map(|(e, _)| e.rel_path.as_str()).collect();
        assert!(rels.contains(&"hello.txt"));
        assert!(rels.contains(&"sub/note.md"));
        assert_eq!(entries[0].0.sha256.len(), 64);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
