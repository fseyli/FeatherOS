//! Background processing of pending media items.
//!
//! A dispatcher task feeds item ids to worker threads that run at low CPU and
//! I/O priority (children such as FFmpeg inherit it). Each worker reads
//! metadata, makes thumbnails and looks up the place; a committer task writes
//! the results. A result is only stored if the file has not changed meanwhile.

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use serde::Serialize;
use serde_json::Value;
use tokio::sync::mpsc;

use super::{
    indexer::resolve_visible,
    meta::{self, Audio, Visual},
    thumbs::{self, Target},
    tools::Tools,
};
use crate::state::AppState;

#[derive(Clone, Debug)]
pub struct Task {
    pub id: i64,
    pub kind: String,
    pub media_type: String,
    pub virtual_path: String,
    pub size: i64,
    pub modified: i64,
    pub thumb_version: i64,
    /// Gallery edit recipe (JSON), applied to the previews.
    pub edits: Option<String>,
    /// Library folder (virtual) and the path inside it.
    pub root: String,
    pub relative: String,
}

#[derive(Debug, Default, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub index: i64,
    pub codec: Option<String>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub default: bool,
    pub channels: Option<i64>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct VideoInfo {
    pub container: Option<String>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub pix_fmt: Option<String>,
    pub hdr: bool,
    pub bitrate: Option<i64>,
    pub duration: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub audio_tracks: Vec<Track>,
    pub subtitle_tracks: Vec<Track>,
    pub chapters: Vec<(f64, f64, Option<String>)>,
}

#[derive(Debug, Default)]
pub struct Outcome {
    pub fingerprint: Option<String>,
    pub visual: Option<Visual>,
    pub audio: Option<Audio>,
    pub video: Option<VideoInfo>,
    pub place: Option<super::places::Place>,
    /// New thumbnail version, when thumbnails were written.
    pub thumb_version: Option<i64>,
    /// Problems worth showing (thumbnail failures are not fatal).
    pub error: Option<String>,
    /// The file could not be read at all.
    pub failed: bool,
    pub phash: Option<i64>,
    pub content_hash: Option<String>,
    pub motion_offset: Option<i64>,
    /// Movies libraries: title, show, season, episode and artwork.
    pub video_meta: Option<super::video::VideoMeta>,
    /// Chromaprint of the first minutes (episodes), as raw bytes.
    pub audio_print: Option<Vec<u8>>,
    /// Trickplay sprites were written for this thumbnail version, every N seconds.
    pub trickplay_interval: Option<f64>,
    /// Intro and credits from chapter names.
    pub chapter_intro: Option<(f64, f64)>,
    pub chapter_credits: Option<f64>,
}

/// Lowers the calling thread's CPU and I/O priority (Linux).
fn lower_priority() {
    #[cfg(target_os = "linux")]
    // SAFETY: plain syscalls on the calling thread with constant arguments.
    unsafe {
        let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
        libc::setpriority(libc::PRIO_PROCESS, tid, 10);
        // IOPRIO_WHO_PROCESS = 1, IOPRIO_CLASS_IDLE = 3 << 13.
        libc::syscall(libc::SYS_ioprio_set, 1, tid as libc::c_int, 3 << 13);
    }
}

fn str_field(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned).filter(|s| !s.is_empty())
}

fn track(s: &Value) -> Track {
    Track {
        index: s.get("index").and_then(Value::as_i64).unwrap_or(0),
        codec: str_field(s, "codec_name"),
        language: s.pointer("/tags/language").and_then(Value::as_str).map(str::to_owned).filter(|l| l != "und"),
        title: s.pointer("/tags/title").and_then(Value::as_str).map(|t| t.chars().take(120).collect()),
        default: s.pointer("/disposition/default").and_then(Value::as_i64) == Some(1),
        channels: s.get("channels").and_then(Value::as_i64),
    }
}

/// Stream, track and chapter details from ffprobe.
pub fn probe_video(path: &Path) -> Result<VideoInfo, String> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-protocol_whitelist", "file", "-print_format", "json", "-show_format", "-show_streams", "-show_chapters"])
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("ffprobe could not start: {e}"))?;
    if !out.status.success() {
        return Err("ffprobe could not read this video".into());
    }
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let streams = v.get("streams").and_then(Value::as_array).cloned().unwrap_or_default();
    fn of<'a>(streams: &'a [Value], ty: &'a str) -> impl Iterator<Item = &'a Value> + Clone {
        streams.iter().filter(move |s| s.get("codec_type").and_then(Value::as_str) == Some(ty))
    }
    let video = of(&streams, "video").find(|s| s.pointer("/disposition/attached_pic").and_then(Value::as_i64) != Some(1));
    let audio_tracks: Vec<Track> = of(&streams, "audio").map(track).collect();
    let transfer = video.and_then(|s| str_field(s, "color_transfer")).unwrap_or_default();
    let chapters = v
        .get("chapters")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|c| {
                    let start = c.get("start_time")?.as_str()?.parse().ok()?;
                    let end = c.get("end_time")?.as_str()?.parse().ok()?;
                    Some((start, end, c.pointer("/tags/title").and_then(Value::as_str).map(|t| t.chars().take(120).collect())))
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(VideoInfo {
        container: v.pointer("/format/format_name").and_then(Value::as_str).map(str::to_owned),
        video_codec: video.and_then(|s| str_field(s, "codec_name")),
        audio_codec: audio_tracks.first().and_then(|t| t.codec.clone()),
        pix_fmt: video.and_then(|s| str_field(s, "pix_fmt")),
        hdr: matches!(transfer.as_str(), "smpte2084" | "arib-std-b67"),
        bitrate: v.pointer("/format/bit_rate").and_then(Value::as_str).and_then(|b| b.parse().ok()),
        duration: v.pointer("/format/duration").and_then(Value::as_str).and_then(|d| d.parse().ok()).filter(|d: &f64| d.is_finite() && *d > 0.0),
        width: video.and_then(|s| s.get("width")).and_then(Value::as_u64).and_then(|w| u32::try_from(w).ok()),
        height: video.and_then(|s| s.get("height")).and_then(Value::as_u64).and_then(|h| u32::try_from(h).ok()),
        audio_tracks,
        subtitle_tracks: of(&streams, "subtitle").map(track).collect(),
        chapters,
    })
}

/// Movie artwork: `<video>.jpg`, then `poster`/`folder`/`cover` in the folder.
fn movie_artwork(video: &Path) -> Option<PathBuf> {
    for ext in ["jpg", "jpeg", "png", "webp"] {
        let candidate = video.with_extension(ext);
        if std::fs::symlink_metadata(&candidate).is_ok_and(|m| m.is_file() && m.len() <= 24 * 1024 * 1024) {
            return Some(candidate);
        }
    }
    meta::folder_artwork(video, &["poster", "folder", "cover"])
}

fn artwork_thumbs(path: &Path, target: &Target) -> Result<(), String> {
    let img = thumbs::decode(image::ImageReader::open(path).map_err(|e| e.to_string())?)?;
    thumbs::from_image(&img, target)
}

/// Largest file hashed in full for exact-duplicate detection.
const MAX_HASHED: u64 = 4 * 1024 * 1024 * 1024;

fn content_hash(path: &Path) -> Option<String> {
    let len = std::fs::metadata(path).ok()?.len();
    if len > MAX_HASHED {
        return None;
    }
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(std::fs::File::open(path).ok()?).ok()?;
    Some(hasher.finalize().to_hex().to_string())
}

/// Gallery photos: similar-photo hash, exact hash, motion photo video and edits.
fn gallery_extras(path: &Path, task: &Task, target: &Target, out: &mut Outcome, problems: &mut Vec<String>) {
    if task.kind != "gallery" {
        return;
    }
    out.content_hash = content_hash(path);
    let is_jpeg = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg"));
    if is_jpeg && std::fs::metadata(path).is_ok_and(|m| m.len() <= 96 * 1024 * 1024)
        && let Ok(bytes) = std::fs::read(path)
    {
        out.motion_offset = super::edit::motion_offset(&bytes).and_then(|o| i64::try_from(o).ok());
    }
    let preview = match image::ImageReader::open(&target.preview).map_err(|e| e.to_string()).and_then(thumbs::decode) {
        Ok(img) => img,
        Err(e) => {
            problems.push(format!("preview: {e}"));
            return;
        }
    };
    out.phash = Some(super::edit::dhash(&preview));
    let Some(recipe) = task.edits.as_deref().and_then(|e| serde_json::from_str::<super::edit::Recipe>(e).ok()).filter(|r| !r.is_identity()) else {
        return;
    };
    // Keep the unedited preview for the editor, then show the edits everywhere else.
    let base = thumbs::path(target.preview.parent().and_then(|p| p.parent()).unwrap_or(Path::new(".")), task.id, task.thumb_version + 1, thumbs::Size::Base);
    if let Err(e) = thumbs::write_jpeg_public(&preview, &base) {
        problems.push(format!("unedited preview: {e}"));
    }
    if let Err(e) = thumbs::from_image(&super::edit::apply(&preview, &recipe), target) {
        problems.push(format!("edited preview: {e}"));
    }
}

/// Trickplay: one sprite sheet (10×10 tiles, 240 px wide) per 100 previews.
pub fn trickplay_dir(cache: &Path, id: i64, version: i64) -> PathBuf {
    cache.join("trick").join(format!("{id}-{version}"))
}

fn make_trickplay(src: &Path, dir: &Path, duration: f64) -> Result<f64, String> {
    let interval = (duration / 400.0).max(10.0).ceil();
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-skip_frame", "nokey", "-i"])
        .arg(src)
        .args(["-an", "-sn", "-vf", &format!("fps=1/{interval},scale=240:-2,tile=10x10"), "-q:v", "6", "-f", "image2"])
        .arg(dir.join("%03d.jpg"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() || !dir.join("001.jpg").exists() {
        let _ = std::fs::remove_dir_all(dir);
        return Err("trickplay previews could not be made".into());
    }
    Ok(interval)
}

/// Raw Chromaprint of the first ten minutes (needs FFmpeg built with chromaprint).
fn audio_print(src: &Path) -> Option<Vec<u8>> {
    let out = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-t", "600", "-i"])
        .arg(src)
        .args(["-map", "0:a:0", "-ac", "1", "-ar", "11025", "-f", "chromaprint", "-fp_format", "raw", "pipe:1"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    (out.status.success() && out.stdout.len() >= 4 * 120).then_some(out.stdout)
}

#[allow(clippy::too_many_arguments)]
fn movie_extras(state: &AppState, tools: &Tools, task: &Task, path: &Path, duration: Option<f64>, target: &Target, mut out: Outcome, mut problems: Vec<String>) -> Outcome {
    let library = resolve_visible(state, &task.root).ok();
    let meta = library.as_deref().map(|lib| super::video::analyse(lib, &task.relative));
    let art = |rel: &Option<String>| rel.as_ref().zip(library.as_ref()).map(|(r, lib)| lib.join(r));
    let thumbs_result = match meta.as_ref().and_then(|m| art(&m.poster)) {
        Some(poster) => artwork_thumbs(&poster, target).or_else(|_| thumbs::video(tools, path, duration, target)),
        None => match movie_artwork(path) {
            Some(a) => artwork_thumbs(&a, target).or_else(|_| thumbs::video(tools, path, duration, target)),
            None => thumbs::video(tools, path, duration, target),
        },
    };
    match thumbs_result {
        Ok(()) => out.thumb_version = Some(task.thumb_version + 1),
        Err(e) => problems.push(format!("preview: {e}")),
    }
    if tools.ffmpeg
        && let Some(d) = duration.filter(|d| *d >= 120.0)
    {
        let dir = trickplay_dir(&state.media.cache_dir, task.id, task.thumb_version + 1);
        match make_trickplay(path, &dir, d) {
            Ok(interval) => out.trickplay_interval = Some(interval),
            Err(e) => problems.push(e),
        }
    }
    if let Some(info) = &out.video {
        for (start, end, title) in &info.chapters {
            let t = title.as_deref().unwrap_or_default().to_lowercase();
            if (t.contains("intro") || t.contains("opening") || t == "op") && out.chapter_intro.is_none() {
                out.chapter_intro = Some((*start, *end));
            } else if t.contains("credit") || t.contains("ending") || t == "ed" {
                out.chapter_credits = Some(*start);
            }
        }
    }
    if tools.ffmpeg && meta.as_ref().is_some_and(|m| m.kind == "episode") && out.chapter_intro.is_none() {
        out.audio_print = audio_print(path);
    }
    out.video_meta = meta;
    out.failed = out.visual.is_none() && out.thumb_version.is_none();
    if !problems.is_empty() {
        out.error = Some(problems.join("; ").chars().take(500).collect());
    }
    out
}

/// Does the work for one item. Runs on a worker thread.
pub fn process(state: &AppState, tools: &Tools, task: &Task) -> Outcome {
    let mut out = Outcome::default();
    let path = match resolve_visible(state, &task.virtual_path) {
        Ok(p) if p.is_file() => p,
        Ok(_) => {
            out.failed = true;
            out.error = Some("the file is no longer there".into());
            return out;
        }
        Err(e) => {
            out.failed = true;
            out.error = Some(format!("the file could not be opened: {e}"));
            return out;
        }
    };
    out.fingerprint = meta::fingerprint(&path).ok();
    let next_version = task.thumb_version + 1;
    let target = Target::new(&state.media.cache_dir, task.id, next_version);
    let mut problems: Vec<String> = Vec::new();
    let thumbs_result = match task.media_type.as_str() {
        "image" => {
            match meta::read_visual(&path) {
                Ok(v) => out.visual = Some(v),
                Err(e) => problems.push(format!("metadata: {e}")),
            }
            thumbs::photo(tools, &path, &target).inspect(|()| {
                gallery_extras(&path, task, &target, &mut out, &mut problems);
            })
        }
        "video" => {
            let mut visual = meta::read_visual(&path).unwrap_or_default();
            if tools.ffprobe {
                match probe_video(&path) {
                    Ok(info) => {
                        visual.duration = visual.duration.or(info.duration);
                        visual.width = info.width.or(visual.width);
                        visual.height = info.height.or(visual.height);
                        out.video = Some(info);
                    }
                    Err(e) => problems.push(e),
                }
            }
            let duration = visual.duration;
            out.visual = Some(visual);
            if task.kind == "movies" {
                return movie_extras(state, tools, task, &path, duration, &target, out, problems);
            }
            match (task.kind.as_str(), movie_artwork(&path)) {
                ("movies", Some(art)) => artwork_thumbs(&art, &target).or_else(|_| thumbs::video(tools, &path, duration, &target)),
                _ => thumbs::video(tools, &path, duration, &target),
            }
            .inspect(|()| {
                if task.kind == "gallery" {
                    out.content_hash = content_hash(&path);
                }
            })
        }
        "audio" => match meta::read_audio(&path) {
            Ok((audio, cover)) => {
                out.audio = Some(audio);
                match cover {
                    Some(bytes) => thumbs::from_bytes(&bytes, &target),
                    None => match meta::folder_artwork(&path, &["cover", "folder", "front", "album"]) {
                        Some(art) => artwork_thumbs(&art, &target),
                        None => Err(String::new()),
                    },
                }
            }
            Err(e) => {
                problems.push(e);
                Err(String::new())
            }
        },
        other => Err(format!("unknown media type {other}")),
    };
    match thumbs_result {
        Ok(()) => out.thumb_version = Some(next_version),
        // Empty means "no artwork exists", which is not an error.
        Err(e) if e.is_empty() => {}
        Err(e) => problems.push(format!("preview: {e}")),
    }
    if let Some(v) = &out.visual
        && let (Some(lat), Some(lon)) = (v.lat, v.lon)
    {
        out.place = state.media.places().and_then(|g| g.lookup(lat, lon));
    }
    out.failed = out.visual.is_none() && out.audio.is_none() && out.thumb_version.is_none();
    if !problems.is_empty() {
        out.error = Some(problems.join("; ").chars().take(500).collect());
    }
    out
}

/// Writes one outcome. Skipped when the file changed while it was processed.
async fn commit(state: &AppState, task: &Task, out: &Outcome) -> Result<bool, sqlx::Error> {
    let v = out.visual.clone().unwrap_or_default();
    let (width, height) = v.display_size();
    let duration = v.duration.or_else(|| out.audio.as_ref().and_then(|a| a.duration));
    let (taken_at, date_source) = match (task.media_type.as_str(), v.taken_at) {
        ("audio", _) => (None, None),
        (_, Some(t)) => (Some(t), Some("exif")),
        (_, None) => (Some(task.modified), Some("file")),
    };
    let mut tx = state.db.begin().await?;
    let updated = sqlx::query(
        "UPDATE media_items SET state = ?, error = ?, attempts = attempts + 1, fingerprint = COALESCE(?, fingerprint),
            thumb_version = COALESCE(?, thumb_version),
            taken_at = CASE WHEN manual_date = 1 THEN taken_at ELSE ? END,
            date_source = CASE WHEN manual_date = 1 THEN date_source ELSE ? END, width = ?, height = ?, duration = ?,
            camera_make = ?, camera_model = ?, lens = ?, iso = ?, f_number = ?, exposure = ?, focal_length = ?,
            lat = CASE WHEN manual_location = 1 THEN lat ELSE ? END, lon = CASE WHEN manual_location = 1 THEN lon ELSE ? END,
            place = CASE WHEN manual_location = 1 THEN place ELSE ? END, country = CASE WHEN manual_location = 1 THEN country ELSE ? END,
            phash = ?, content_hash = ?, motion_offset = ?
         WHERE id = ? AND size = ? AND modified = ? AND state = 0",
    )
    .bind(if out.failed { 2 } else { 1 })
    .bind(&out.error)
    .bind(&out.fingerprint)
    .bind(out.thumb_version)
    .bind(taken_at)
    .bind(date_source)
    .bind(width)
    .bind(height)
    .bind(duration)
    .bind(&v.make)
    .bind(&v.model)
    .bind(&v.lens)
    .bind(v.iso)
    .bind(v.f_number)
    .bind(&v.exposure)
    .bind(v.focal_length)
    .bind(v.lat)
    .bind(v.lon)
    .bind(out.place.as_ref().map(|p| p.label.clone()))
    .bind(out.place.as_ref().map(|p| p.country.clone()))
    .bind(out.phash)
    .bind(&out.content_hash)
    .bind(out.motion_offset)
    .bind(task.id)
    .bind(task.size)
    .bind(task.modified)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        return Ok(false);
    }
    let name: String = sqlx::query_scalar("SELECT name FROM media_items WHERE id = ?").bind(task.id).fetch_one(&mut *tx).await?;
    let mut title = None;
    let mut people = None;
    if let Some(a) = &out.audio {
        sqlx::query(
            "INSERT INTO media_audio (item_id, title, artist, album_artist, album, track_no, disc_no, year, genre, bitrate, sample_rate, bit_depth, channels,
                rg_track_gain, rg_album_gain, has_cover, lyrics) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (item_id) DO UPDATE SET title = excluded.title, artist = excluded.artist, album_artist = excluded.album_artist,
                album = excluded.album, track_no = excluded.track_no, disc_no = excluded.disc_no, year = excluded.year, genre = excluded.genre,
                bitrate = excluded.bitrate, sample_rate = excluded.sample_rate, bit_depth = excluded.bit_depth, channels = excluded.channels,
                rg_track_gain = excluded.rg_track_gain, rg_album_gain = excluded.rg_album_gain, has_cover = excluded.has_cover, lyrics = excluded.lyrics",
        )
        .bind(task.id)
        .bind(&a.title)
        .bind(&a.artist)
        .bind(&a.album_artist)
        .bind(&a.album)
        .bind(a.track_no)
        .bind(a.disc_no)
        .bind(a.year)
        .bind(&a.genre)
        .bind(a.bitrate)
        .bind(a.sample_rate)
        .bind(a.bit_depth)
        .bind(a.channels)
        .bind(a.rg_track_gain)
        .bind(a.rg_album_gain)
        .bind(out.thumb_version.is_some())
        .bind(&a.lyrics)
        .execute(&mut *tx)
        .await?;
        // Artist and album records (album artist first, as music players group by it).
        let artist_name = a.album_artist.clone().or_else(|| a.artist.clone()).unwrap_or_else(|| "Unknown artist".into());
        let album_name = a.album.clone().unwrap_or_else(|| "Unknown album".into());
        sqlx::query("INSERT INTO music_artists (name) VALUES (?) ON CONFLICT (name) DO NOTHING").bind(&artist_name).execute(&mut *tx).await?;
        let artist_id: i64 = sqlx::query_scalar("SELECT id FROM music_artists WHERE name = ?").bind(&artist_name).fetch_one(&mut *tx).await?;
        sqlx::query("INSERT INTO music_albums (artist_id, name) VALUES (?, ?) ON CONFLICT (artist_id, name) DO NOTHING").bind(artist_id).bind(&album_name).execute(&mut *tx).await?;
        let album_id: i64 = sqlx::query_scalar("SELECT id FROM music_albums WHERE artist_id = ? AND name = ?").bind(artist_id).bind(&album_name).fetch_one(&mut *tx).await?;
        sqlx::query("UPDATE media_audio SET artist_id = ?, album_id = ? WHERE item_id = ?").bind(artist_id).bind(album_id).bind(task.id).execute(&mut *tx).await?;
        title = a.title.clone();
        people = Some([a.artist.as_deref(), a.album_artist.as_deref(), a.album.as_deref(), a.genre.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" "));
    }
    if let Some(info) = &out.video {
        let json = |v: &Vec<Track>| serde_json::to_string(v).unwrap_or_else(|_| "[]".into());
        let chapters = serde_json::to_string(&info.chapters.iter().map(|(s, e, t)| serde_json::json!({"start": s, "end": e, "title": t})).collect::<Vec<_>>()).unwrap_or_else(|_| "[]".into());
        sqlx::query(
            "INSERT INTO media_video (item_id, container, video_codec, audio_codec, pix_fmt, hdr, bitrate, audio_tracks, subtitle_tracks, chapters)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (item_id) DO UPDATE SET container = excluded.container, video_codec = excluded.video_codec, audio_codec = excluded.audio_codec,
                pix_fmt = excluded.pix_fmt, hdr = excluded.hdr, bitrate = excluded.bitrate, audio_tracks = excluded.audio_tracks,
                subtitle_tracks = excluded.subtitle_tracks, chapters = excluded.chapters",
        )
        .bind(task.id)
        .bind(&info.container)
        .bind(&info.video_codec)
        .bind(&info.audio_codec)
        .bind(&info.pix_fmt)
        .bind(info.hdr)
        .bind(info.bitrate)
        .bind(json(&info.audio_tracks))
        .bind(json(&info.subtitle_tracks))
        .bind(chapters)
        .execute(&mut *tx)
        .await?;
    }
    let mut intro_season: Option<(i64, i64)> = None;
    if let Some(m) = &out.video_meta {
        let library_id: i64 = sqlx::query_scalar("SELECT library_id FROM media_items WHERE id = ?").bind(task.id).fetch_one(&mut *tx).await?;
        let show_id = match &m.show {
            Some(show) => {
                sqlx::query(
                    "INSERT INTO video_shows (library_id, folder, title, year, plot, genres, content_rating, poster, backdrop) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
                     ON CONFLICT (library_id, folder) DO UPDATE SET title = excluded.title, year = excluded.year, plot = excluded.plot, genres = excluded.genres,
                        content_rating = excluded.content_rating, poster = excluded.poster, backdrop = excluded.backdrop",
                )
                .bind(library_id)
                .bind(&show.folder)
                .bind(&show.title)
                .bind(show.year)
                .bind(&show.plot)
                .bind(serde_json::to_string(&show.genres).unwrap_or_else(|_| "[]".into()))
                .bind(&show.content_rating)
                .bind(&show.poster)
                .bind(&show.backdrop)
                .execute(&mut *tx)
                .await?;
                Some(sqlx::query_scalar::<_, i64>("SELECT id FROM video_shows WHERE library_id = ? AND folder = ?").bind(library_id).bind(&show.folder).fetch_one(&mut *tx).await?)
            }
            None => None,
        };
        let (intro, credits) = (out.chapter_intro, out.chapter_credits);
        sqlx::query(
            "INSERT INTO video_meta (item_id, kind, title, sort_title, year, plot, tagline, genres, content_rating, min_age, director, cast_names, studio,
                collection, show_id, season, episode, episode_end, poster, backdrop, intro_start, intro_end, credits_start, intro_checked, trickplay, trickplay_interval)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (item_id) DO UPDATE SET kind = excluded.kind, title = excluded.title, sort_title = excluded.sort_title, year = excluded.year,
                plot = excluded.plot, tagline = excluded.tagline, genres = excluded.genres, content_rating = excluded.content_rating, min_age = excluded.min_age,
                director = excluded.director, cast_names = excluded.cast_names, studio = excluded.studio, collection = excluded.collection,
                show_id = excluded.show_id, season = excluded.season, episode = excluded.episode, episode_end = excluded.episode_end,
                poster = excluded.poster, backdrop = excluded.backdrop,
                intro_start = COALESCE(excluded.intro_start, video_meta.intro_start), intro_end = COALESCE(excluded.intro_end, video_meta.intro_end),
                credits_start = COALESCE(excluded.credits_start, video_meta.credits_start),
                intro_checked = CASE WHEN excluded.intro_start IS NOT NULL THEN 1 ELSE 0 END,
                trickplay = excluded.trickplay, trickplay_interval = excluded.trickplay_interval",
        )
        .bind(task.id)
        .bind(m.kind)
        .bind(&m.title)
        .bind(&m.sort_title)
        .bind(m.year)
        .bind(&m.plot)
        .bind(&m.tagline)
        .bind(serde_json::to_string(&m.genres).unwrap_or_else(|_| "[]".into()))
        .bind(&m.content_rating)
        .bind(m.min_age)
        .bind(&m.director)
        .bind(serde_json::to_string(&m.cast).unwrap_or_else(|_| "[]".into()))
        .bind(&m.studio)
        .bind(&m.collection)
        .bind(show_id)
        .bind(m.season)
        .bind(m.episode)
        .bind(m.episode_end)
        .bind(&m.poster)
        .bind(&m.backdrop)
        .bind(intro.map(|i| i.0))
        .bind(intro.map(|i| i.1))
        .bind(credits)
        .bind(intro.is_some())
        .bind(if out.trickplay_interval.is_some() { out.thumb_version.unwrap_or(0) } else { 0 })
        .bind(out.trickplay_interval)
        .execute(&mut *tx)
        .await?;
        if let Some(print) = &out.audio_print {
            sqlx::query("INSERT INTO video_fingerprints (item_id, seconds, data) VALUES (?, ?, ?) ON CONFLICT (item_id) DO UPDATE SET seconds = excluded.seconds, data = excluded.data")
                .bind(task.id)
                .bind(print.len() as f64 / 4.0 * super::video::FP_STEP)
                .bind(print)
                .execute(&mut *tx)
                .await?;
            if let (Some(show), Some(season)) = (show_id, m.season) {
                intro_season = Some((show, season));
            }
        }
        title = Some(match &m.show {
            Some(show) => format!("{} {}", show.title, m.title),
            None => m.title.clone(),
        });
        people = Some([m.director.clone().unwrap_or_default(), m.cast.join(" "), m.collection.clone().unwrap_or_default(), m.genres.join(" ")].join(" "));
    }
    let camera = [v.make.as_deref(), v.model.as_deref(), v.lens.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" ");
    sqlx::query("DELETE FROM media_search WHERE rowid = ?").bind(task.id).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO media_search (rowid, name, title, people, place, camera) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(task.id)
        .bind(search_name(&name))
        .bind(title)
        .bind(people)
        .bind(out.place.as_ref().map(|p| p.label.clone()))
        .bind(camera)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    if let Some((show, season)) = intro_season {
        let state = state.clone();
        tokio::spawn(async move {
            if let Err(err) = match_intros(&state, show, season).await {
                tracing::warn!(show, season, error = %err, "intro detection failed");
            }
        });
    }
    if out.thumb_version.is_some() && task.thumb_version > 0 {
        let _ = std::fs::remove_dir_all(trickplay_dir(&state.media.cache_dir, task.id, task.thumb_version));
        let cache = state.media.cache_dir.clone();
        let (id, old) = (task.id, task.thumb_version);
        let _ = tokio::task::spawn_blocking(move || {
            for size in [thumbs::Size::Thumb, thumbs::Size::Preview, thumbs::Size::Base] {
                let _ = std::fs::remove_file(thumbs::path(&cache, id, old, size));
            }
        })
        .await;
    }
    Ok(true)
}

/// Compares episodes of one season that have no intro yet with their
/// neighbours and stores the shared opening, if one is at least 15 s long.
pub async fn match_intros(state: &AppState, show: i64, season: i64) -> Result<(), sqlx::Error> {
    let rows: Vec<(i64, i64, Vec<u8>, i64)> = sqlx::query_as(
        "SELECT m.item_id, COALESCE(m.episode, 0), f.data, m.intro_checked FROM video_meta m JOIN video_fingerprints f ON f.item_id = m.item_id
         WHERE m.show_id = ? AND m.season = ? ORDER BY m.episode",
    )
    .bind(show)
    .bind(season)
    .fetch_all(&state.db)
    .await?;
    if rows.len() < 2 {
        return Ok(());
    }
    let found = tokio::task::spawn_blocking(move || {
        let prints: Vec<Vec<u32>> = rows.iter().map(|r| super::video::parse_fingerprint(&r.2)).collect();
        let mut result: Vec<(i64, Option<(f64, f64)>)> = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            if row.3 == 1 {
                continue;
            }
            // The nearest other episodes usually share the same opening.
            let mut best: Option<(f64, f64)> = None;
            for j in [i.wrapping_sub(1), i + 1, i.wrapping_sub(2), i + 2] {
                let Some(other) = prints.get(j).filter(|_| j != i) else { continue };
                if let Some((mine, _)) = super::video::shared_segment(&prints[i], other, 15.0)
                    && best.is_none_or(|b| mine.1 - mine.0 > b.1 - b.0)
                {
                    best = Some(mine);
                }
                if best.is_some() {
                    break;
                }
            }
            result.push((row.0, best));
        }
        result
    })
    .await
    .unwrap_or_default();
    for (item, intro) in found {
        sqlx::query("UPDATE video_meta SET intro_start = COALESCE(?, intro_start), intro_end = COALESCE(?, intro_end), intro_checked = 1 WHERE item_id = ?")
            .bind(intro.map(|i| i.0))
            .bind(intro.map(|i| i.1))
            .bind(item)
            .execute(&state.db)
            .await?;
    }
    Ok(())
}

/// File names split into words for search: "IMG_2041-edit.jpg" → "IMG 2041 edit jpg".
pub fn search_name(name: &str) -> String {
    name.chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

async fn next_batch(state: &AppState) -> Result<Vec<Task>, sqlx::Error> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: i64,
        kind: String,
        media_type: String,
        root: String,
        relative_path: String,
        size: i64,
        modified: i64,
        thumb_version: i64,
        edits: Option<String>,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT i.id, l.kind, i.media_type, l.path AS root, i.relative_path, i.size, i.modified, i.thumb_version, i.edits
         FROM media_items i JOIN media_libraries l ON l.id = i.library_id
         WHERE i.state = 0 ORDER BY i.id DESC LIMIT 64",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| Task {
            id: r.id,
            kind: r.kind,
            media_type: r.media_type,
            virtual_path: format!("{}/{}", r.root.trim_end_matches('/'), r.relative_path),
            root: r.root.clone(),
            relative: r.relative_path.clone(),
            size: r.size,
            modified: r.modified,
            thumb_version: r.thumb_version,
            edits: r.edits,
        })
        .collect())
}

fn start_thread(state: AppState, index: usize, rx: Arc<std::sync::Mutex<mpsc::Receiver<Task>>>, done: mpsc::UnboundedSender<(Task, Outcome)>) {
    let desired = state.media.desired_workers.clone();
    let running = state.media.running_workers.clone();
    running.fetch_add(1, Ordering::SeqCst);
    let running_on_error = running.clone();
    let spawned = std::thread::Builder::new().name(format!("feather-media-{index}")).spawn(move || {
        lower_priority();
        loop {
            if index >= desired.load(Ordering::SeqCst) {
                break;
            }
            let task = {
                let mut guard = rx.lock().unwrap_or_else(|e| e.into_inner());
                guard.blocking_recv()
            };
            let Some(task) = task else { break };
            let tools = state.media.tools();
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| process(&state, &tools, &task))).unwrap_or_else(|_| Outcome {
                failed: true,
                error: Some("processing this file crashed the decoder".into()),
                ..Outcome::default()
            });
            if done.send((task, outcome)).is_err() {
                break;
            }
        }
        running.fetch_sub(1, Ordering::SeqCst);
    });
    if spawned.is_err() {
        running_on_error.fetch_sub(1, Ordering::SeqCst);
        tracing::error!("could not start a media worker thread");
    }
}

/// Ensures the configured number of worker threads exist.
fn ensure_threads(state: &AppState, rx: &Arc<std::sync::Mutex<mpsc::Receiver<Task>>>, done: &mpsc::UnboundedSender<(Task, Outcome)>, started: &AtomicUsize) {
    let desired = state.media.desired_workers.load(Ordering::SeqCst);
    // Threads above the desired count exit on their own after their current item.
    while started.load(Ordering::SeqCst) < desired {
        let index = started.fetch_add(1, Ordering::SeqCst);
        start_thread(state.clone(), index, rx.clone(), done.clone());
    }
    let running = state.media.running_workers.load(Ordering::SeqCst);
    if running < desired && started.load(Ordering::SeqCst) > running {
        // Some threads exited after a reduction; allow restarting them.
        started.store(running, Ordering::SeqCst);
    }
}

pub fn spawn(state: AppState) {
    let (task_tx, task_rx) = mpsc::channel::<Task>(8);
    let task_rx = Arc::new(std::sync::Mutex::new(task_rx));
    let (done_tx, mut done_rx) = mpsc::unbounded_channel::<(Task, Outcome)>();

    // Committer.
    let committer = state.clone();
    tokio::spawn(async move {
        while let Some((task, outcome)) = done_rx.recv().await {
            match commit(&committer, &task, &outcome).await {
                Ok(_) => {
                    let mut a = committer.media.activity.lock().unwrap_or_else(|e| e.into_inner());
                    if outcome.failed {
                        a.failed += 1;
                        a.last_error = outcome.error.clone().map(|e| format!("{}: {e}", task.virtual_path));
                    } else {
                        a.processed += 1;
                    }
                }
                Err(err) => {
                    tracing::warn!(item = task.id, error = %err, "could not store media processing result");
                    committer.media.note_error(format!("database: {err}"));
                }
            }
            committer.media.in_flight.lock().unwrap_or_else(|e| e.into_inner()).remove(&task.id);
            committer.media.wake.notify_one();
        }
    });

    // Dispatcher.
    tokio::spawn(async move {
        let started = AtomicUsize::new(0);
        loop {
            ensure_threads(&state, &task_rx, &done_tx, &started);
            if state.media.settings().paused {
                let _ = tokio::time::timeout(Duration::from_secs(30), state.media.wake.notified()).await;
                continue;
            }
            let batch = match next_batch(&state).await {
                Ok(b) => b,
                Err(err) => {
                    tracing::warn!(error = %err, "could not read pending media items");
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    continue;
                }
            };
            let fresh: Vec<Task> = {
                let mut in_flight = state.media.in_flight.lock().unwrap_or_else(|e| e.into_inner());
                batch.into_iter().filter(|t| in_flight.insert(t.id)).collect()
            };
            if fresh.is_empty() {
                let _ = tokio::time::timeout(Duration::from_secs(60), state.media.wake.notified()).await;
                continue;
            }
            for task in fresh {
                if task_tx.send(task).await.is_err() {
                    return;
                }
            }
        }
    });
}

/// Deletes cached thumbnails whose item is gone or has a newer version, and
/// artist and album records no track points to any more.
pub async fn sweep_cache(state: &AppState) -> Result<usize, String> {
    let _ = sqlx::query("DELETE FROM music_albums WHERE id NOT IN (SELECT album_id FROM media_audio WHERE album_id IS NOT NULL)").execute(&state.db).await;
    let _ = sqlx::query("DELETE FROM music_artists WHERE id NOT IN (SELECT artist_id FROM media_audio WHERE artist_id IS NOT NULL)").execute(&state.db).await;
    let rows: Vec<(i64, i64)> = sqlx::query_as("SELECT id, thumb_version FROM media_items").fetch_all(&state.db).await.map_err(|e| e.to_string())?;
    let live: std::collections::HashMap<i64, i64> = rows.into_iter().collect();
    let cache = state.media.cache_dir.clone();
    tokio::task::spawn_blocking(move || {
        let mut removed = 0;
        let Ok(shards) = std::fs::read_dir(&cache) else { return Ok(0) };
        for shard in shards.flatten() {
            let Ok(files) = std::fs::read_dir(shard.path()) else { continue };
            for file in files.flatten() {
                let name = file.file_name().to_string_lossy().into_owned();
                let mut parts = name.trim_end_matches(".jpg").split('-');
                let (Some(id), Some(ver)) = (parts.next().and_then(|p| p.parse::<i64>().ok()), parts.next().and_then(|p| p.parse::<i64>().ok())) else {
                    // Leftover partial writes.
                    if name.contains(".part") && std::fs::remove_file(file.path()).is_ok() {
                        removed += 1;
                    }
                    continue;
                };
                if live.get(&id) != Some(&ver) {
                    // Trickplay folders live under trick/<id>-<version>.
                    let gone = if file.path().is_dir() { std::fs::remove_dir_all(file.path()).is_ok() } else { std::fs::remove_file(file.path()).is_ok() };
                    if gone {
                        removed += 1;
                    }
                }
            }
        }
        Ok(removed)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Total size of the thumbnail cache in bytes.
pub fn cache_size(dir: &Path) -> u64 {
    let Ok(shards) = std::fs::read_dir(dir) else { return 0 };
    shards.flatten().filter_map(|s| std::fs::read_dir(s.path()).ok()).flat_map(|files| files.flatten()).filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum()
}
