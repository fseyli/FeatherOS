//! Automatic indexing: follows library folders with inotify (through the
//! `notify` crate) and rescans a library a few seconds after its files stop
//! changing. Scheduled full rescans catch anything the watcher missed, and
//! run every 30 minutes when watching is off or unavailable.

use std::{
    collections::HashSet,
    path::PathBuf,
    time::Duration,
};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc;

use super::{indexer, worker};
use crate::{db, state::AppState};

/// Quiet time after the last change before a library is rescanned.
const SETTLE: Duration = Duration::from_secs(8);
const FALLBACK_RESCAN_SECS: i64 = 30 * 60;

pub struct Handle {
    _watcher: RecommendedWatcher,
}

/// Library roots on disk, longest first so nested libraries match precisely.
async fn roots(state: &AppState) -> Vec<(i64, PathBuf)> {
    let libraries: Vec<(i64, String)> = sqlx::query_as("SELECT id, path FROM media_libraries").fetch_all(&state.db).await.unwrap_or_default();
    let resolver = state.clone();
    let mut roots = tokio::task::spawn_blocking(move || libraries.into_iter().filter_map(|(id, path)| indexer::resolve_visible(&resolver, &path).ok().map(|p| (id, p))).collect::<Vec<_>>())
        .await
        .unwrap_or_default();
    roots.sort_by_key(|(_, p)| std::cmp::Reverse(p.as_os_str().len()));
    roots
}

/// (Re)builds the folder watcher for the current libraries.
pub async fn rewatch(state: &AppState, events: &mpsc::UnboundedSender<Vec<PathBuf>>) {
    let enabled = state.media.settings().watch;
    *state.media.watcher.lock().unwrap_or_else(|e| e.into_inner()) = None;
    if !enabled {
        *state.media.watch_status.lock().unwrap_or_else(|e| e.into_inner()) = super::WatchStatus { active: false, folders: 0, error: None };
        return;
    }
    let roots = roots(state).await;
    let tx = events.clone();
    let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(event) = res
            && !matches!(event.kind, EventKind::Access(_))
        {
            let _ = tx.send(event.paths);
        }
    });
    let mut status = super::WatchStatus::default();
    match watcher {
        Ok(mut watcher) => {
            let mut errors = Vec::new();
            for (_, root) in &roots {
                match watcher.watch(root, RecursiveMode::Recursive) {
                    Ok(()) => status.folders += 1,
                    Err(e) => errors.push(e.to_string()),
                }
            }
            status.active = status.folders > 0 || roots.is_empty();
            if !errors.is_empty() {
                // Typically fs.inotify.max_user_watches on very large libraries.
                status.error = Some(format!("{} folder(s) could not be watched: {}", errors.len(), errors[0]));
            }
            *state.media.watcher.lock().unwrap_or_else(|e| e.into_inner()) = Some(Handle { _watcher: watcher });
        }
        Err(e) => status.error = Some(format!("folder watching is unavailable: {e}")),
    }
    *state.media.watch_status.lock().unwrap_or_else(|e| e.into_inner()) = status;
}

/// Runs one library scan, waiting for the global scan slot.
async fn scan_now(state: &AppState, id: i64) {
    let Ok(_slot) = state.media_scan.clone().acquire_owned().await else { return };
    match indexer::scan(state, id).await {
        Ok(stats) => {
            state.media.activity.lock().unwrap_or_else(|e| e.into_inner()).last_auto_scan = Some(db::now());
            if stats.added + stats.changed + stats.moved + stats.removed > 0 {
                tracing::info!(library = id, ?stats, "media library updated automatically");
            }
        }
        Err(err) => {
            tracing::warn!(library = id, error = %err, "automatic media scan failed");
            state.media.note_error(format!("automatic scan of library {id}: {err}"));
        }
    }
}

/// Signals sent to the watch loop from API handlers.
pub enum Signal {
    /// Libraries were added or removed, or watching was switched on or off.
    Rewatch,
}

pub fn spawn(state: AppState) {
    let (events_tx, mut events_rx) = mpsc::unbounded_channel::<Vec<PathBuf>>();
    let (signal_tx, mut signal_rx) = mpsc::unbounded_channel::<Signal>();
    *state.media.signals.lock().unwrap_or_else(|e| e.into_inner()) = Some(signal_tx);
    tokio::spawn(async move {
        rewatch(&state, &events_tx).await;
        let mut library_roots = roots(&state).await;
        let mut dirty: HashSet<i64> = HashSet::new();
        let mut settle = tokio::time::interval(SETTLE);
        let mut schedule = tokio::time::interval(Duration::from_secs(300));
        let mut last_sweep = 0i64;
        loop {
            tokio::select! {
                Some(paths) = events_rx.recv() => {
                    for path in paths {
                        if let Some((id, _)) = library_roots.iter().find(|(_, root)| path.starts_with(root)) {
                            dirty.insert(*id);
                        }
                    }
                    // Restart the quiet period.
                    settle.reset();
                }
                Some(Signal::Rewatch) = signal_rx.recv() => {
                    rewatch(&state, &events_tx).await;
                    library_roots = roots(&state).await;
                }
                _ = settle.tick() => {
                    for id in std::mem::take(&mut dirty) {
                        scan_now(&state, id).await;
                    }
                }
                _ = schedule.tick() => {
                    let settings = state.media.settings();
                    let watching = state.media.watch_status.lock().unwrap_or_else(|e| e.into_inner()).active;
                    let every = if !watching { Some(FALLBACK_RESCAN_SECS) } else if settings.rescan_hours > 0 { Some(i64::from(settings.rescan_hours) * 3600) } else { None };
                    let now = db::now();
                    if let Some(every) = every {
                        let due: Vec<i64> = sqlx::query_scalar("SELECT id FROM media_libraries WHERE last_scan IS NULL OR last_scan <= ?")
                            .bind(now - every).fetch_all(&state.db).await.unwrap_or_default();
                        for id in due {
                            scan_now(&state, id).await;
                        }
                    }
                    if now - last_sweep >= 86_400 {
                        last_sweep = now;
                        match crate::api::gallery::sweep_trash(&state).await {
                            Ok(n) if n > 0 => tracing::info!(removed = n, "emptied expired Gallery recycle bin items"),
                            Ok(_) => {}
                            Err(e) => tracing::warn!(error = %e, "Gallery recycle bin sweep failed"),
                        }
                        match worker::sweep_cache(&state).await {
                            Ok(n) if n > 0 => tracing::info!(removed = n, "removed stale media thumbnails"),
                            Ok(_) => {}
                            Err(e) => tracing::warn!(error = %e, "media cache sweep failed"),
                        }
                    }
                }
            }
        }
    });
}

/// Asks the watch loop to rebuild its watcher (after library changes).
pub fn request_rewatch(state: &AppState) {
    if let Some(tx) = state.media.signals.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        let _ = tx.send(Signal::Rewatch);
    }
}

