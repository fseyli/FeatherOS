//! Space reclaimer: exact duplicate files anywhere in your storage (Gallery
//! already groups similar photos itself). You pick the copy to keep; the
//! others become hard links to it (same bytes, space comes back instantly)
//! or go to the Recycle Bin. Nothing is removed without you choosing.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use axum::{Json, extract::State};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    state::AppState,
};

/// Files smaller than this aren't worth a link.
const MIN_SIZE: u64 = 1024 * 1024;

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    size: u64,
    files: Vec<String>,
}

#[derive(Default)]
struct Scan {
    running: bool,
    finished_at: Option<i64>,
    scanned: u64,
    groups: Vec<Group>,
    error: Option<String>,
}

static SCAN: Mutex<Option<Scan>> = Mutex::new(None);

fn sha_file(path: &Path, limit: Option<u64>) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut left = limit.unwrap_or(u64::MAX);
    while left > 0 {
        let want = buf.len().min(left as usize);
        let n = f.read(&mut buf[..want]).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        left -= n as u64;
    }
    Some(hex::encode(h.finalize()))
}

/// Groups of identical files under `root` (size, then first 64 KB, then everything).
pub fn find_duplicates(root: &Path, progress: &mut dyn FnMut(u64)) -> Vec<Group> {
    let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    let mut stack = vec![root.to_path_buf()];
    let mut seen = 0u64;
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(ft) = e.file_type() else { continue };
            // Skip the Recycle Bin, hidden folders and app data (databases change under us).
            if name.starts_with('.') || (dir == root && name.eq_ignore_ascii_case("AppData")) {
                continue;
            }
            if ft.is_dir() {
                stack.push(e.path());
            } else if ft.is_file()
                && let Ok(m) = e.metadata()
                && m.len() >= MIN_SIZE
            {
                by_size.entry(m.len()).or_default().push(e.path());
                seen += 1;
                if seen % 500 == 0 {
                    progress(seen);
                }
            }
        }
    }
    progress(seen);
    let mut groups = Vec::new();
    for (size, paths) in by_size.into_iter().filter(|(_, p)| p.len() > 1) {
        let mut by_head: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for p in paths {
            if let Some(h) = sha_file(&p, Some(64 * 1024)) {
                by_head.entry(h).or_default().push(p);
            }
        }
        for (_, cands) in by_head.into_iter().filter(|(_, p)| p.len() > 1) {
            let mut by_full: HashMap<String, Vec<PathBuf>> = HashMap::new();
            for p in cands {
                if let Some(h) = sha_file(&p, None) {
                    by_full.entry(h).or_default().push(p);
                }
            }
            for (_, same) in by_full.into_iter().filter(|(_, p)| p.len() > 1) {
                // Already hard-linked copies don't take extra space.
                #[cfg(unix)]
                let same = {
                    use std::os::unix::fs::MetadataExt;
                    let mut inodes = std::collections::HashSet::new();
                    same.into_iter().filter(|p| std::fs::metadata(p).map(|m| inodes.insert((m.dev(), m.ino()))).unwrap_or(false)).collect::<Vec<_>>()
                };
                if same.len() > 1 {
                    groups.push(Group { size, files: same.iter().map(|p| p.display().to_string()).collect() });
                }
            }
        }
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g.size * (g.files.len() as u64 - 1)));
    groups
}

/// `POST /api/insights/duplicates/scan` — start a scan in the background.
pub async fn scan(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    {
        let mut g = SCAN.lock().unwrap();
        if g.as_ref().is_some_and(|s| s.running) {
            return Ok(Json(json!({ "running": true })));
        }
        *g = Some(Scan { running: true, ..Default::default() });
    }
    let root = super::files::Root::open(&state)?;
    let real = root.existing("/")?;
    tokio::task::spawn_blocking(move || {
        let groups = find_duplicates(&real, &mut |n| {
            if let Some(s) = SCAN.lock().unwrap().as_mut() {
                s.scanned = n;
            }
        });
        let groups: Vec<Group> = groups
            .into_iter()
            .map(|g| Group { size: g.size, files: g.files.iter().map(|f| root.to_virtual(Path::new(f))).collect() })
            .collect();
        if let Some(s) = SCAN.lock().unwrap().as_mut() {
            s.running = false;
            s.finished_at = Some(db::now());
            s.groups = groups;
        }
    });
    Ok(Json(json!({ "running": true })))
}

/// `GET /api/insights/duplicates` — scan progress and the groups found.
pub async fn results(_user: AuthUser) -> ApiResult<Json<Value>> {
    let g = SCAN.lock().unwrap();
    let Some(s) = g.as_ref() else { return Ok(Json(json!({ "running": false, "finishedAt": null, "groups": [] }))) };
    let reclaimable: u64 = s.groups.iter().map(|g| g.size * (g.files.len() as u64 - 1)).sum();
    Ok(Json(json!({
        "running": s.running, "finishedAt": s.finished_at, "scanned": s.scanned, "error": s.error,
        "reclaimable": reclaimable, "groups": s.groups.iter().take(300).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
pub struct Resolve {
    keep: String,
    remove: Vec<String>,
    /// link | trash
    mode: String,
}

/// `POST /api/insights/duplicates/resolve` — keep one copy; link or bin the rest.
/// Every file is checked again (same bytes) right before it's touched.
pub async fn resolve(user: AuthUser, State(state): State<AppState>, Json(r): Json<Resolve>) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    if !matches!(r.mode.as_str(), "link" | "trash") || r.remove.is_empty() || r.remove.contains(&r.keep) {
        return Err(AppError::BadRequest("Choose one copy to keep and the others to clean up".into()));
    }
    let root = super::files::Root::open(&state)?;
    let keep = root.existing(&r.keep)?;
    let keep_hash = {
        let k = keep.clone();
        tokio::task::spawn_blocking(move || sha_file(&k, None)).await.map_err(|e| AppError::Internal(e.into()))?
    }
    .ok_or_else(|| AppError::BadRequest("The copy to keep can't be read".into()))?;
    let mut freed = 0u64;
    let mut done = Vec::new();
    for v in &r.remove {
        let other = root.existing(v)?;
        let o = other.clone();
        let (hash, size) = tokio::task::spawn_blocking(move || (sha_file(&o, None), std::fs::metadata(&o).map(|m| m.len()).unwrap_or(0)))
            .await
            .map_err(|e| AppError::Internal(e.into()))?;
        if hash.as_deref() != Some(keep_hash.as_str()) {
            return Err(AppError::Conflict(format!("{v} changed since the scan, so it was left alone")));
        }
        if r.mode == "link" {
            let tmp = other.with_extension("feather-link-tmp");
            std::fs::hard_link(&keep, &tmp).map_err(|_| AppError::BadRequest(format!("{v} is on a different disk, so it can't be linked; use the Recycle Bin instead")))?;
            std::fs::rename(&tmp, &other)?;
        } else {
            super::file_extras::trash_path(&state, &root, &other, &user.username).await?;
        }
        freed += size;
        done.push(v.clone());
    }
    if let Some(s) = SCAN.lock().unwrap().as_mut() {
        s.groups.retain(|g| !g.files.contains(&r.keep));
    }
    db::audit(&state.db, Some(&user.username), "reclaim.duplicates", Some(&format!("{} file(s) ({})", done.len(), r.mode)), None).await;
    Ok(Json(json!({ "freed": freed, "files": done })))
}

#[cfg(test)]
mod tests {
    use super::find_duplicates;

    #[test]
    fn finds_identical_files_only() {
        let dir = std::env::temp_dir().join(format!("feather-dupes-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::create_dir_all(dir.join("b")).unwrap();
        let big = vec![7u8; 1024 * 1024 + 10];
        let mut other = big.clone();
        *other.last_mut().unwrap() = 8;
        std::fs::write(dir.join("a/x.bin"), &big).unwrap();
        std::fs::write(dir.join("b/y.bin"), &big).unwrap();
        std::fs::write(dir.join("b/z.bin"), &other).unwrap();
        std::fs::write(dir.join("b/small.txt"), b"tiny").unwrap();
        let g = find_duplicates(&dir, &mut |_| {});
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].files.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
