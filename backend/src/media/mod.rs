//! Media engine: indexing, metadata, thumbnails and background processing for
//! Feather Gallery, Movies and Music.
//!
//! - `indexer` walks library folders and records new, changed, moved and
//!   removed files without losing favourites or playback state on a move.
//! - `watch` follows library folders with inotify and rescans after changes.
//! - `worker` processes pending items on low-priority threads: metadata,
//!   thumbnails, places and the search index.
//! - `hw` detects working hardware video encoders for transcoding.

pub mod hls;
pub mod hw;
pub mod indexer;
pub mod meta;
pub mod edit;
pub mod places;
pub mod thumbs;
pub mod tools;
pub mod video;
pub mod watch;
pub mod worker;

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, RwLock,
        atomic::{AtomicUsize, Ordering},
    },
};

use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use crate::{config::Config, state::AppState};

/// Which kind of files each app indexes.
pub fn classify(kind: &str, path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "tiff" | "tif" | "heic" | "heif" | "avif" | "dng" | "cr2" | "cr3" | "nef" | "arw" | "orf" | "rw2" | "raf"
            if kind == "gallery" =>
        {
            Some("image")
        }
        "mp4" | "m4v" | "mov" | "mkv" | "webm" | "avi" | "mpg" | "mpeg" | "ts" | "m2ts" | "3gp" if kind == "gallery" || kind == "movies" => Some("video"),
        "mp3" | "flac" | "m4a" | "aac" | "wav" | "aiff" | "aif" | "ogg" | "oga" | "opus" | "wma" | "ape" | "dsf" | "dff" | "alac" | "wv" if kind == "music" => Some("audio"),
        _ => None,
    }
}

/// Persisted engine settings (`settings.media_engine`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Settings {
    /// Worker threads for metadata and thumbnails (1–8).
    pub workers: usize,
    /// Follow library folders and index changes automatically.
    pub watch: bool,
    /// Full rescan interval in hours; 0 turns scheduled rescans off.
    pub rescan_hours: u32,
    /// Stop background processing (scans still record changes).
    pub paused: bool,
    /// `auto`, `off`, `vaapi`, `qsv` or `nvenc`.
    pub hwaccel: String,
}

impl Default for Settings {
    fn default() -> Self {
        let cpus = std::thread::available_parallelism().map_or(1, usize::from);
        Self { workers: if cpus <= 2 { 1 } else { 2 }, watch: true, rescan_hours: 24, paused: false, hwaccel: "auto".into() }
    }
}

impl Settings {
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=8).contains(&self.workers) {
            return Err("workers must be between 1 and 8".into());
        }
        if self.rescan_hours > 168 {
            return Err("rescans can be at most 168 hours apart".into());
        }
        if !matches!(self.hwaccel.as_str(), "auto" | "off" | "vaapi" | "qsv" | "nvenc") {
            return Err("hardware acceleration must be auto, off, vaapi, qsv or nvenc".into());
        }
        Ok(())
    }
}

#[derive(Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchStatus {
    pub active: bool,
    pub folders: usize,
    pub error: Option<String>,
}

#[derive(Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    /// Items finished since the daemon started.
    pub processed: u64,
    pub failed: u64,
    pub last_error: Option<String>,
    /// Unix time of the last automatic or scheduled scan.
    pub last_auto_scan: Option<i64>,
}

pub struct Engine {
    pub tools: RwLock<tools::Tools>,
    pub settings: RwLock<Settings>,
    pub cache_dir: PathBuf,
    geonames_dir: PathBuf,
    geo: OnceLock<Option<places::Gazetteer>>,
    /// Wakes the dispatcher when work arrives or a worker finishes.
    pub wake: Notify,
    /// Number of worker threads that should be running.
    pub desired_workers: Arc<AtomicUsize>,
    pub running_workers: Arc<AtomicUsize>,
    pub in_flight: Mutex<std::collections::HashSet<i64>>,
    pub activity: Mutex<Activity>,
    pub watch_status: Mutex<WatchStatus>,
    pub watcher: Mutex<Option<watch::Handle>>,
    pub hw: tokio::sync::Mutex<Option<hw::Report>>,
    pub signals: Mutex<Option<tokio::sync::mpsc::UnboundedSender<watch::Signal>>>,
    /// Movie streaming sessions and watch-together rooms.
    pub hls: hls::Sessions,
    pub rooms: crate::api::movies::Rooms,
}

impl Engine {
    pub fn new(cfg: &Config) -> Self {
        Self {
            tools: RwLock::new(tools::Tools::default()),
            settings: RwLock::new(Settings::default()),
            cache_dir: cfg.data_dir.join("media-cache"),
            geonames_dir: cfg.geonames_dir.clone(),
            geo: OnceLock::new(),
            wake: Notify::new(),
            desired_workers: Arc::new(AtomicUsize::new(0)),
            running_workers: Arc::new(AtomicUsize::new(0)),
            in_flight: Mutex::new(Default::default()),
            activity: Mutex::new(Activity::default()),
            watch_status: Mutex::new(WatchStatus::default()),
            watcher: Mutex::new(None),
            hw: tokio::sync::Mutex::new(None),
            signals: Mutex::new(None),
            hls: hls::Sessions::default(),
            rooms: Default::default(),
        }
    }

    pub fn tools(&self) -> tools::Tools {
        *self.tools.read().unwrap_or_else(|e| e.into_inner())
    }

    pub fn settings(&self) -> Settings {
        self.settings.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The gazetteer, loaded on first use. `None` when the files are missing.
    pub fn places(&self) -> Option<&places::Gazetteer> {
        self.geo
            .get_or_init(|| match places::Gazetteer::load(&self.geonames_dir) {
                Ok(g) => {
                    tracing::info!(cities = g.len(), "loaded GeoNames gazetteer");
                    Some(g)
                }
                Err(err) => {
                    tracing::info!(dir = %self.geonames_dir.display(), error = %err, "GeoNames gazetteer not available; photo places stay empty");
                    None
                }
            })
            .as_ref()
    }

    pub fn places_loaded(&self) -> Option<bool> {
        self.geo.get().map(Option::is_some)
    }

    pub fn note_error(&self, error: String) {
        let mut a = self.activity.lock().unwrap_or_else(|e| e.into_inner());
        a.failed += 1;
        a.last_error = Some(error);
    }

    pub fn busy_workers(&self) -> usize {
        self.in_flight.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    pub fn set_workers(&self, n: usize) {
        self.desired_workers.store(n, Ordering::SeqCst);
    }
}

pub const SETTINGS_KEY: &str = "media_engine";

pub async fn load_settings(db: &sqlx::SqlitePool) -> Settings {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(SETTINGS_KEY).fetch_optional(db).await.ok().flatten();
    raw.and_then(|r| serde_json::from_str::<Settings>(&r).ok()).filter(|s| s.validate().is_ok()).unwrap_or_default()
}

pub async fn save_settings(db: &sqlx::SqlitePool, s: &Settings) -> Result<(), sqlx::Error> {
    let json = serde_json::to_string(s).unwrap_or_default();
    sqlx::query("INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value")
        .bind(SETTINGS_KEY)
        .bind(json)
        .execute(db)
        .await?;
    Ok(())
}

/// Starts tool detection, workers, folder watching and scheduled rescans.
pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        let detected = tokio::task::spawn_blocking(tools::Tools::detect).await.unwrap_or_default();
        *state.media.tools.write().unwrap_or_else(|e| e.into_inner()) = detected;
        let settings = load_settings(&state.db).await;
        tracing::info!(?detected, workers = settings.workers, watch = settings.watch, "media engine starting");
        *state.media.settings.write().unwrap_or_else(|e| e.into_inner()) = settings.clone();
        state.media.set_workers(settings.workers);
        worker::spawn(state.clone());
        watch::spawn(state.clone());
        // Stop streaming sessions nobody watches any more; clear leftovers from a restart.
        let _ = std::fs::remove_dir_all(state.cfg.data_dir.join("hls"));
        let reaper = state.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                reaper.media.hls.reap();
            }
        });
        if detected.ffmpeg {
            let report = hw::detect().await;
            tracing::info!(encoders = ?report.encoders.iter().filter(|e| e.works).map(|e| e.name).collect::<Vec<_>>(), "hardware video encoders checked");
            *state.media.hw.lock().await = Some(report);
        }
    });
}
