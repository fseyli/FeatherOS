//! Library indexing: walks a library folder and records what changed since the
//! last scan. Moved or renamed files keep their item id, so favourites, watch
//! progress and album membership follow the file.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use serde::Serialize;
use sqlx::{QueryBuilder, Sqlite};

use super::{classify, meta};
use crate::{
    api::files::Root,
    db,
    error::{ApiResult, AppError},
    state::AppState,
};

pub const MAX_SCAN_ENTRIES: usize = 500_000;

/// Accepts only visible, absolute virtual paths under the Files root.
pub fn normalize_path(path: &str) -> ApiResult<String> {
    let valid = path.len() <= 4096
        && path.starts_with('/')
        && !path.starts_with("//")
        && path.split('/').skip(1).all(|part| {
            !part.is_empty() && !part.starts_with('.') && !part.ends_with(".feather-part") && !part.contains(['\\', ':']) && !part.chars().any(char::is_control)
        });
    if !valid {
        return Err(AppError::BadRequest("choose a visible folder or file under All files".into()));
    }
    Ok(path.into())
}

/// Resolves a virtual path without following symbolic links anywhere on the way.
pub fn resolve_visible(state: &AppState, path: &str) -> ApiResult<PathBuf> {
    normalize_path(path)?;
    let root = Root::open(state)?;
    let mut parent = root.existing("/")?;
    for part in path.split('/').skip(1) {
        parent.push(part);
        let metadata = fs::symlink_metadata(&parent).map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { AppError::NotFound } else { e.into() })?;
        if metadata.is_symlink() {
            return Err(AppError::Forbidden("media libraries cannot follow symbolic links".into()));
        }
    }
    let resolved = root.existing(path)?;
    if resolved != parent {
        return Err(AppError::Forbidden("media must remain in its registered storage directory".into()));
    }
    Ok(resolved)
}

#[derive(Debug, Clone)]
pub struct Found {
    pub relative_path: String,
    pub name: String,
    pub media_type: &'static str,
    pub size: i64,
    pub modified: i64,
}

/// Walks a library folder. Hidden entries, partial uploads and symbolic links are skipped.
pub fn walk(dir: &Path, kind: &str) -> ApiResult<Vec<Found>> {
    let mut stack = vec![fs::read_dir(dir)?];
    let mut files = Vec::new();
    let mut visited = 0;
    while let Some(level) = stack.last_mut() {
        let Some(entry) = level.next() else {
            stack.pop();
            continue;
        };
        let entry = entry?;
        visited += 1;
        if visited > MAX_SCAN_ENTRIES {
            return Err(AppError::BadRequest("library exceeded the scan entry limit".into()));
        }
        let Ok(name) = entry.file_name().into_string() else { continue };
        if normalize_path(&format!("/{name}")).is_err() {
            continue;
        }
        let ty = entry.file_type()?;
        let path = entry.path();
        if ty.is_dir() {
            if stack.len() >= 96 {
                return Err(AppError::BadRequest("directory nesting exceeded the scan limit".into()));
            }
            stack.push(fs::read_dir(path)?);
        } else if ty.is_file()
            && let Some(media_type) = classify(kind, &path)
        {
            let meta = entry.metadata()?;
            let relative = path.strip_prefix(dir).map_err(|e| AppError::Internal(e.into()))?;
            let relative_path = relative.to_str().ok_or_else(|| AppError::BadRequest("invalid media filename".into()))?.replace('\\', "/");
            if relative_path.len() > 4094 {
                continue;
            }
            files.push(Found {
                relative_path,
                name,
                media_type,
                size: meta.len().min(i64::MAX as u64) as i64,
                modified: meta.modified().ok().and_then(|v| v.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs().min(i64::MAX as u64) as i64),
            });
        }
    }
    Ok(files)
}

#[derive(Debug, Default, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScanStats {
    pub total: usize,
    pub added: usize,
    pub changed: usize,
    pub moved: usize,
    pub removed: usize,
}

struct Known {
    id: i64,
    size: i64,
    modified: i64,
    fingerprint: Option<String>,
}

/// Scans one library and writes the differences in a single transaction. A
/// failed walk leaves the previous index untouched.
pub async fn scan(state: &AppState, library_id: i64) -> ApiResult<ScanStats> {
    let (kind, path): (String, String) = sqlx::query_as("SELECT kind, path FROM media_libraries WHERE id = ?").bind(library_id).fetch_optional(&state.db).await?.ok_or(AppError::NotFound)?;
    let rows: Vec<(i64, String, i64, i64, Option<String>)> =
        sqlx::query_as("SELECT id, relative_path, size, modified, fingerprint FROM media_items WHERE library_id = ? AND trash_id IS NULL").bind(library_id).fetch_all(&state.db).await?;
    // Items sent to the recycle bin from Gallery keep their row (albums, favourites)
    // until the bin is emptied; if the file comes back it is matched by path.
    let trashed: HashMap<String, i64> = sqlx::query_as::<_, (String, i64)>("SELECT relative_path, id FROM media_items WHERE library_id = ? AND trash_id IS NOT NULL")
        .bind(library_id)
        .fetch_all(&state.db)
        .await?
        .into_iter()
        .collect();
    let mut known: HashMap<String, Known> = rows.into_iter().map(|(id, rel, size, modified, fingerprint)| (rel, Known { id, size, modified, fingerprint })).collect();

    let walk_state = state.clone();
    let walk_kind = kind.clone();
    let (dir, found) = tokio::task::spawn_blocking(move || {
        let dir = resolve_visible(&walk_state, &path)?;
        let found = walk(&dir, &walk_kind)?;
        Ok::<_, AppError>((dir, found))
    })
    .await
    .map_err(|e| AppError::Internal(e.into()))??;

    let mut stats = ScanStats { total: found.len(), ..ScanStats::default() };
    let mut new_files = Vec::new();
    let mut changed = Vec::new();
    let mut restored = Vec::new();
    for file in found {
        if let Some(id) = trashed.get(&file.relative_path) {
            restored.push((*id, file));
            continue;
        }
        match known.remove(&file.relative_path) {
            Some(k) if k.size == file.size && k.modified == file.modified => {}
            Some(k) => changed.push((k.id, file)),
            None => new_files.push(file),
        }
    }
    // Whatever is left in `known` is gone from its old path. Match those against
    // new files of the same size by fingerprint to detect moves and renames.
    let missing: Vec<(String, Known)> = known.into_iter().collect();
    let mut moved: Vec<(i64, Found)> = Vec::new();
    let mut removed: Vec<i64> = missing.iter().map(|(_, k)| k.id).collect();
    if !missing.is_empty() && !new_files.is_empty() {
        let by_size: HashMap<i64, Vec<(i64, Option<String>)>> = missing.iter().fold(HashMap::new(), |mut m, (_, k)| {
            m.entry(k.size).or_insert_with(Vec::new).push((k.id, k.fingerprint.clone()));
            m
        });
        let candidates: Vec<(usize, PathBuf)> =
            new_files.iter().enumerate().filter(|(_, f)| by_size.contains_key(&f.size)).map(|(i, f)| (i, dir.join(&f.relative_path))).collect();
        let prints = tokio::task::spawn_blocking(move || candidates.into_iter().filter_map(|(i, p)| meta::fingerprint(&p).ok().map(|fp| (i, fp))).collect::<Vec<_>>())
            .await
            .map_err(|e| AppError::Internal(e.into()))?;
        let mut taken = std::collections::HashSet::new();
        let mut matched = std::collections::HashSet::new();
        for (i, fp) in prints {
            let size = new_files[i].size;
            if let Some((id, _)) = by_size[&size].iter().find(|(id, known)| known.as_deref() == Some(fp.as_str()) && !taken.contains(id)) {
                taken.insert(*id);
                matched.insert(i);
                moved.push((*id, new_files[i].clone()));
            }
        }
        removed.retain(|id| !taken.contains(id));
        let mut index = 0;
        new_files.retain(|_| {
            let keep = !matched.contains(&index);
            index += 1;
            keep
        });
    }
    stats.added = new_files.len();
    stats.changed = changed.len();
    stats.moved = moved.len();
    stats.removed = removed.len();

    let now = db::now();
    let mut tx = state.db.begin().await?;
    for id in &removed {
        sqlx::query("DELETE FROM media_items WHERE id = ?").bind(id).execute(&mut *tx).await?;
    }
    for (id, file) in &moved {
        sqlx::query("UPDATE media_items SET relative_path = ?, name = ?, modified = ? WHERE id = ?")
            .bind(&file.relative_path)
            .bind(&file.name)
            .bind(file.modified)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    for (id, file) in &restored {
        sqlx::query("UPDATE media_items SET trash_id = NULL, trashed_at = NULL, size = ?, modified = ?, state = 0 WHERE id = ?")
            .bind(file.size)
            .bind(file.modified)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    for (id, file) in &changed {
        sqlx::query("UPDATE media_items SET name = ?, media_type = ?, size = ?, modified = ?, state = 0, error = NULL, attempts = 0 WHERE id = ?")
            .bind(&file.name)
            .bind(file.media_type)
            .bind(file.size)
            .bind(file.modified)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    for chunk in new_files.chunks(128) {
        let mut query = QueryBuilder::<Sqlite>::new("INSERT INTO media_items (library_id, relative_path, name, media_type, size, modified, scan_generation, state, added_at) ");
        query.push_values(chunk, |mut row, file| {
            row.push_bind(library_id).push_bind(&file.relative_path).push_bind(&file.name).push_bind(file.media_type).push_bind(file.size).push_bind(file.modified).push_bind(0).push_bind(0).push_bind(now);
        });
        query.build().execute(&mut *tx).await?;
    }
    sqlx::query("UPDATE media_libraries SET last_scan = ? WHERE id = ?").bind(now).bind(library_id).execute(&mut *tx).await?;
    tx.commit().await?;
    if kind == "gallery" {
        pair_live_photos(state, library_id).await?;
    }
    if stats.added + stats.changed > 0 {
        state.media.wake.notify_one();
    }
    tracing::debug!(library_id, ?stats, "media library scanned");
    Ok(stats)
}

/// Apple Live Photos are an image plus a short .mov with the same name. The
/// clip plays in the viewer and is hidden from the timeline.
pub async fn pair_live_photos(state: &AppState, library_id: i64) -> ApiResult<()> {
    let rows: Vec<(i64, String, String, i64)> =
        sqlx::query_as("SELECT id, relative_path, media_type, size FROM media_items WHERE library_id = ? AND trash_id IS NULL").bind(library_id).fetch_all(&state.db).await?;
    let stem = |p: &str| p.rsplit_once('.').map_or(p, |(s, _)| s).to_lowercase();
    let clips: HashMap<String, i64> = rows
        .iter()
        .filter(|(_, p, t, size)| t == "video" && *size <= 20 * 1024 * 1024 && (p.to_lowercase().ends_with(".mov") || p.to_lowercase().ends_with(".mp4")))
        .map(|(id, p, _, _)| (stem(p), *id))
        .collect();
    let mut tx = state.db.begin().await?;
    sqlx::query("UPDATE media_items SET live_part = 0 WHERE library_id = ?").bind(library_id).execute(&mut *tx).await?;
    for (id, path, media_type, _) in &rows {
        if media_type != "image" {
            continue;
        }
        let clip = clips.get(&stem(path)).copied();
        sqlx::query("UPDATE media_items SET live_video_id = ? WHERE id = ?").bind(clip).bind(id).execute(&mut *tx).await?;
        if let Some(clip) = clip {
            sqlx::query("UPDATE media_items SET live_part = 1 WHERE id = ?").bind(clip).execute(&mut *tx).await?;
        }
    }
    tx.commit().await?;
    Ok(())
}
