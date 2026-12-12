//! First-party media libraries for Feather Gallery, Movies and Music. Files
//! stay where they are under the Files root; the media engine
//! (`crate::media`) indexes them, reads metadata and makes thumbnails.

use std::collections::{HashMap, HashSet};
#[cfg(test)]
use std::{fs, time::UNIX_EPOCH};

use axum::{
    Json, Router,
    extract::{Path, Query, Request, State},
    http::{HeaderValue, StatusCode, header},
    response::Response,
    routing::{get, post, put},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{FromRow, QueryBuilder, Sqlite};
use tokio::sync::mpsc;

use super::{files, stacks::RunEvent};
use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    media::{self, indexer, thumbs, worker},
    state::AppState,
};

const PAGE_SIZE: i64 = 60;
const MAX_QUEUE_ITEMS: usize = 250;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/token", post(media_token))
        .route("/engine", get(engine_status))
        .route("/engine/settings", put(engine_settings))
        .route("/engine/retry", post(engine_retry))
        .route("/engine/rebuild", post(engine_rebuild))
        .route("/engine/check", post(engine_check))
        .route("/music/queue", get(queue).put(save_queue))
        .route("/{kind}/libraries", get(libraries).post(create))
        .route("/{kind}/libraries/{id}", axum::routing::delete(remove))
        .route("/{kind}/libraries/{id}/scan", post(scan))
        .route("/{kind}/items", get(items))
        .route("/{kind}/items/{id}/file", get(asset))
        .route("/{kind}/items/{id}/thumb", get(thumb))
        .route("/{kind}/items/{id}/info", get(info))
        .route("/movies/items/{id}/artwork", get(movie_artwork))
        .route("/{kind}/items/{id}/probe", get(probe))
        .route("/{kind}/items/{id}/stream", get(stream))
        .route("/{kind}/items/{id}/state", put(update_item))
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Gallery,
    Movies,
    Music,
}

impl Kind {
    fn key(self) -> &'static str {
        match self {
            Self::Gallery => "gallery",
            Self::Movies => "movies",
            Self::Music => "music",
        }
    }
}

#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
struct Library {
    id: i64,
    name: String,
    path: String,
    shared: bool,
    manageable: bool,
    last_scan: Option<i64>,
    item_count: i64,
    /// Items still waiting for metadata and thumbnails.
    pending_count: i64,
    failed_count: i64,
}

async fn libraries(user: AuthUser, State(state): State<AppState>, Path(kind): Path<Kind>) -> ApiResult<Json<Vec<Library>>> {
    user.require_scope("read")?;
    let rows = sqlx::query_as(
        "SELECT l.id, l.name, l.path, l.shared, (l.owner_id = ?) AS manageable, l.last_scan,
            (SELECT count(*) FROM media_items i WHERE i.library_id = l.id) AS item_count,
            (SELECT count(*) FROM media_items i WHERE i.library_id = l.id AND i.state = 0) AS pending_count,
            (SELECT count(*) FROM media_items i WHERE i.library_id = l.id AND i.state = 2) AS failed_count
         FROM media_libraries l WHERE l.kind = ? AND (l.owner_id = ? OR l.shared = 1)
         ORDER BY l.name COLLATE NOCASE, l.id",
    )
    .bind(user.id)
    .bind(kind.key())
    .bind(user.id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
struct NewLibrary {
    name: String,
    path: String,
    #[serde(default)]
    shared: bool,
}

#[derive(Serialize)]
struct Id {
    id: i64,
}

async fn create(user: AuthUser, State(state): State<AppState>, Path(kind): Path<Kind>, Json(input): Json<NewLibrary>) -> ApiResult<(StatusCode, Json<Id>)> {
    user.require_scope("files")?;
    if input.shared {
        user.require_admin()?;
    }
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err(AppError::BadRequest("library name must contain 1 to 80 visible characters".into()));
    }
    let path = indexer::normalize_path(&input.path)?;
    let root = super::files::Root::open(&state)?;
    super::access::Access::for_user(&state, &user).await?.check(&root.existing(&path)?)?;
    let scan_path = path.clone();
    let state_for_path = state.clone();
    tokio::task::spawn_blocking(move || {
        let dir = indexer::resolve_visible(&state_for_path, &scan_path)?;
        if !dir.is_dir() {
            return Err(AppError::BadRequest("the library source must be a folder".into()));
        }
        std::fs::read_dir(dir)?;
        Ok(())
    })
    .await
    .map_err(|e| AppError::Internal(e.into()))??;
    let result = sqlx::query_scalar(
        "INSERT INTO media_libraries (kind, owner_id, name, path, shared)
         SELECT ?, ?, ?, ?, ? WHERE (SELECT count(*) FROM media_libraries WHERE owner_id = ? AND kind = ?) < 32
         ON CONFLICT (kind, owner_id, path) DO NOTHING RETURNING id",
    )
    .bind(kind.key())
    .bind(user.id)
    .bind(name)
    .bind(&path)
    .bind(input.shared)
    .bind(user.id)
    .bind(kind.key())
    .fetch_optional(&state.db)
    .await?;
    let id = result.ok_or_else(|| AppError::Conflict("this folder is already registered or the library limit was reached".into()))?;
    db::audit(&state.db, Some(&user.username), "media.library_created", Some(kind.key()), None).await;
    media::watch::request_rewatch(&state);
    Ok((StatusCode::CREATED, Json(Id { id })))
}

async fn remove(user: AuthUser, State(state): State<AppState>, Path((kind, id)): Path<(Kind, i64)>) -> ApiResult<StatusCode> {
    user.require_scope("files")?;
    let result = sqlx::query("DELETE FROM media_libraries WHERE id = ? AND kind = ? AND owner_id = ?").bind(id).bind(kind.key()).bind(user.id).execute(&state.db).await?;
    if result.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    db::audit(&state.db, Some(&user.username), "media.library_removed", Some(kind.key()), None).await;
    media::watch::request_rewatch(&state);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ScanAccepted {
    job_id: String,
}

async fn scan(user: AuthUser, State(state): State<AppState>, Path((kind, id)): Path<(Kind, i64)>) -> ApiResult<(StatusCode, Json<ScanAccepted>)> {
    user.require_scope("files")?;
    sqlx::query_scalar::<_, i64>("SELECT id FROM media_libraries WHERE id = ? AND kind = ? AND owner_id = ?")
        .bind(id)
        .bind(kind.key())
        .bind(user.id)
        .fetch_optional(&state.db)
        .await?
        .ok_or(AppError::NotFound)?;
    let slot = state.media_scan.clone().try_acquire_owned().map_err(|_| AppError::Conflict("a media library scan is already running".into()))?;
    let (events, incoming) = mpsc::channel(8);
    let job_id = state.jobs.start("media.scan", "Scan media library", None, Some(&user.username), incoming).await?;
    tokio::spawn(async move {
        let result = indexer::scan(&state, id).await;
        drop(slot);
        match result {
            Ok(s) => {
                let text = format!("{} media files: {} new, {} changed, {} moved or renamed, {} removed", s.total, s.added, s.changed, s.moved, s.removed);
                let _ = events.send(RunEvent::Line { stream: "stdout", text }).await;
                let _ = events.send(RunEvent::Done { code: 0 }).await;
            }
            Err(err) => {
                tracing::warn!(library_id = id, error = ?err, "media scan failed");
                let _ = events
                    .send(RunEvent::Error { message: "Scan failed. Check that the source is mounted and readable and contains at most 500,000 entries.".into() })
                    .await;
            }
        }
    });
    Ok((StatusCode::ACCEPTED, Json(ScanAccepted { job_id })))
}

#[derive(Deserialize)]
struct ItemQuery {
    library: Option<i64>,
    #[serde(default)]
    q: String,
    #[serde(default)]
    favorite: bool,
    #[serde(default)]
    in_progress: bool,
    /// `taken` (default for Gallery), `added`, `name`, `album` or `modified`.
    sort: Option<String>,
    media_type: Option<String>,
    #[serde(default)]
    offset: i64,
    limit: Option<i64>,
}

#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
struct Item {
    id: i64,
    name: String,
    library_name: String,
    media_type: String,
    size: i64,
    modified: i64,
    favorite: bool,
    position: f64,
    /// 0 pending, 1 ready, 2 failed.
    state: i64,
    /// Thumbnail version for `/thumb?v=`; absent until one exists.
    thumb: Option<i64>,
    added_at: Option<i64>,
    taken_at: Option<i64>,
    date_source: Option<String>,
    width: Option<i64>,
    height: Option<i64>,
    duration: Option<f64>,
    place: Option<String>,
    title: Option<String>,
    artist: Option<String>,
    album_artist: Option<String>,
    album: Option<String>,
    track_no: Option<i64>,
    disc_no: Option<i64>,
    year: Option<i64>,
    genre: Option<String>,
}

const ITEM_COLUMNS: &str = "SELECT i.id, i.name, l.name AS library_name, i.media_type, i.size, i.modified,
    COALESCE(s.favorite, 0) AS favorite, COALESCE(s.position, 0.0) AS position, i.state,
    NULLIF(i.thumb_version, 0) AS thumb, i.added_at, i.taken_at, i.date_source, i.width, i.height, i.duration, i.place,
    a.title, a.artist, a.album_artist, a.album, a.track_no, a.disc_no, a.year, a.genre
    FROM media_items i JOIN media_libraries l ON l.id = i.library_id
    LEFT JOIN media_audio a ON a.item_id = i.id
    LEFT JOIN media_state s ON s.item_id = i.id AND s.user_id = ";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ItemPage {
    items: Vec<Item>,
    next_offset: Option<i64>,
}

/// Builds an FTS5 query that matches every word as a prefix: `lis port` →
/// `"lis"* "port"*`. Returns `None` when nothing searchable remains.
fn fts_query(q: &str) -> Option<String> {
    let words: Vec<String> = worker::search_name(q).split_whitespace().take(8).map(|w| format!("\"{}\"*", w.replace('"', ""))).collect();
    (!words.is_empty()).then(|| words.join(" "))
}

async fn items(user: AuthUser, State(state): State<AppState>, Path(kind): Path<Kind>, Query(query): Query<ItemQuery>) -> ApiResult<Json<ItemPage>> {
    user.require_scope("read")?;
    let limit = query.limit.unwrap_or(PAGE_SIZE);
    if query.q.len() > 256 || !(0..=indexer::MAX_SCAN_ENTRIES as i64).contains(&query.offset) || !(1..=500).contains(&limit) {
        return Err(AppError::BadRequest("invalid search, page size or page offset".into()));
    }
    let order = match query.sort.as_deref() {
        None if query.in_progress => "s.played_at DESC, i.id DESC",
        None if matches!(kind, Kind::Gallery) => "COALESCE(i.taken_at, i.modified) DESC, i.id DESC",
        None | Some("modified") => "i.modified DESC, i.id DESC",
        Some("taken") => "COALESCE(i.taken_at, i.modified) DESC, i.id DESC",
        Some("added") => "COALESCE(i.added_at, i.modified) DESC, i.id DESC",
        Some("name") => "COALESCE(a.title, i.name) COLLATE NOCASE, i.id",
        Some("album") => "COALESCE(a.album_artist, a.artist) COLLATE NOCASE, a.album COLLATE NOCASE, a.disc_no, a.track_no, i.name COLLATE NOCASE",
        Some(_) => return Err(AppError::BadRequest("unknown sort order".into())),
    };
    let mut sql = QueryBuilder::<Sqlite>::new(ITEM_COLUMNS);
    sql.push_bind(user.id).push(" WHERE l.kind = ").push_bind(kind.key()).push(" AND (l.owner_id = ").push_bind(user.id).push(" OR l.shared = 1) AND i.trash_id IS NULL AND i.live_part = 0");
    if let Some(library) = query.library {
        sql.push(" AND l.id = ").push_bind(library);
    }
    if let Some(media_type) = &query.media_type {
        if !matches!(media_type.as_str(), "image" | "video" | "audio") {
            return Err(AppError::BadRequest("unknown media type".into()));
        }
        sql.push(" AND i.media_type = ").push_bind(media_type.clone());
    }
    let q = query.q.trim();
    if !q.is_empty() {
        sql.push(" AND (instr(lower(i.name), lower(").push_bind(q.to_owned()).push(")) > 0");
        if let Some(fts) = fts_query(q) {
            sql.push(" OR i.id IN (SELECT rowid FROM media_search WHERE media_search MATCH ").push_bind(fts).push(")");
        }
        sql.push(")");
    }
    if query.favorite {
        sql.push(" AND s.favorite = 1");
    }
    if query.in_progress {
        sql.push(" AND s.position > 0");
    }
    sql.push(" ORDER BY ").push(order).push(" LIMIT ").push_bind(limit + 1).push(" OFFSET ").push_bind(query.offset);
    let mut rows: Vec<Item> = sql.build_query_as().fetch_all(&state.db).await?;
    let next_offset = (rows.len() as i64 > limit).then_some(query.offset + limit);
    rows.truncate(limit as usize);
    Ok(Json(ItemPage { items: rows, next_offset }))
}

async fn item_path(state: &AppState, user: &AuthUser, kind: Kind, id: i64) -> ApiResult<(std::path::PathBuf, String)> {
    user.require_scope("read")?;
    if matches!(kind, Kind::Movies) {
        super::movies::allowed(state, user.id, id).await?;
    }
    let (source, relative, media_type): (String, String, String) = sqlx::query_as(
        "SELECT l.path, i.relative_path, i.media_type FROM media_items i JOIN media_libraries l ON i.library_id = l.id
         WHERE i.id = ? AND l.kind = ? AND (l.owner_id = ? OR l.shared = 1 OR EXISTS (SELECT 1 FROM media_album_items ai JOIN media_albums a ON a.id = ai.album_id LEFT JOIN media_album_members am ON am.album_id = a.id AND am.user_id = ? WHERE ai.item_id = i.id AND (a.owner_id = ? OR am.user_id IS NOT NULL)))",
    )
    .bind(id)
    .bind(kind.key())
    .bind(user.id)
    .bind(user.id)
    .bind(user.id)
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NotFound)?;
    let state = state.clone();
    tokio::task::spawn_blocking(move || {
        let path = indexer::resolve_visible(&state, &format!("{}/{relative}", source.trim_end_matches('/')))?;
        if !path.is_file() {
            return Err(AppError::NotFound);
        }
        Ok((path, media_type))
    })
    .await
    .map_err(|e| AppError::Internal(e.into()))?
}

#[derive(Deserialize)]
struct AssetQuery {
    #[serde(default)]
    download: bool,
}

async fn asset(user: AuthUser, State(state): State<AppState>, Path((kind, id)): Path<(Kind, i64)>, Query(q): Query<AssetQuery>, request: Request) -> ApiResult<Response> {
    let (path, media_type) = item_path(&state, &user, kind, id).await?;
    let mime = mime_guess::from_path(&path).first_raw().unwrap_or("application/octet-stream");
    let inline = !q.download && mime.starts_with(&format!("{media_type}/")) && mime != "image/svg+xml";
    let mut response = files::serve_file(path, inline, request).await?;
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    response.headers_mut().insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    Ok(response)
}

#[derive(Deserialize)]
struct ThumbQuery {
    #[serde(default)]
    size: Option<String>,
    v: Option<i64>,
}

/// Cached thumbnail (360 px) or preview (1440 px). With a matching `v` the
/// response may be cached by the browser for a year.
async fn thumb(user: AuthUser, State(state): State<AppState>, Path((kind, id)): Path<(Kind, i64)>, Query(q): Query<ThumbQuery>, request: Request) -> ApiResult<Response> {
    user.require_scope("read")?;
    if matches!(kind, Kind::Movies) {
        super::movies::allowed(&state, user.id, id).await?;
    }
    let size = thumbs::Size::parse(q.size.as_deref().unwrap_or("thumb")).ok_or_else(|| AppError::BadRequest("size must be thumb, preview or base".into()))?;
    let version: i64 = sqlx::query_scalar(
        "SELECT i.thumb_version FROM media_items i JOIN media_libraries l ON i.library_id = l.id
         WHERE i.id = ? AND l.kind = ? AND (l.owner_id = ? OR l.shared = 1 OR EXISTS (SELECT 1 FROM media_album_items ai JOIN media_albums a ON a.id = ai.album_id LEFT JOIN media_album_members am ON am.album_id = a.id AND am.user_id = ? WHERE ai.item_id = i.id AND (a.owner_id = ? OR am.user_id IS NOT NULL)))",
    )
    .bind(id)
    .bind(kind.key())
    .bind(user.id)
    .bind(user.id)
    .bind(user.id)
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NotFound)?;
    if version == 0 {
        return Err(AppError::NotFound);
    }
    let mut path = thumbs::path(&state.media.cache_dir, id, version, size);
    if size == thumbs::Size::Base && !tokio::fs::try_exists(&path).await.unwrap_or(false) {
        // Not edited: the preview is the unedited image.
        path = thumbs::path(&state.media.cache_dir, id, version, thumbs::Size::Preview);
    }
    if !tokio::fs::try_exists(&path).await.unwrap_or(false) {
        // The cache was cleared: process the item again.
        sqlx::query("UPDATE media_items SET state = 0 WHERE id = ? AND state <> 0").bind(id).execute(&state.db).await?;
        state.media.wake.notify_one();
        return Err(AppError::NotFound);
    }
    let mut response = files::serve_file(path, true, request).await?;
    let cache = if q.v == Some(version) { "private, max-age=31536000, immutable" } else { "private, no-cache" };
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    response.headers_mut().remove(header::CONTENT_DISPOSITION);
    Ok(response)
}

#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
struct Details {
    id: i64,
    name: String,
    relative_path: String,
    library_id: i64,
    library_name: String,
    media_type: String,
    size: i64,
    modified: i64,
    added_at: Option<i64>,
    state: i64,
    error: Option<String>,
    taken_at: Option<i64>,
    date_source: Option<String>,
    width: Option<i64>,
    height: Option<i64>,
    duration: Option<f64>,
    camera_make: Option<String>,
    camera_model: Option<String>,
    lens: Option<String>,
    iso: Option<i64>,
    f_number: Option<f64>,
    exposure: Option<String>,
    focal_length: Option<f64>,
    lat: Option<f64>,
    lon: Option<f64>,
    place: Option<String>,
    country: Option<String>,
    #[sqlx(skip)]
    audio: Option<AudioRow>,
    #[sqlx(skip)]
    video: Option<Value>,
}

#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
struct AudioRow {
    title: Option<String>,
    artist: Option<String>,
    album_artist: Option<String>,
    album: Option<String>,
    track_no: Option<i64>,
    disc_no: Option<i64>,
    year: Option<i64>,
    genre: Option<String>,
    bitrate: Option<i64>,
    sample_rate: Option<i64>,
    bit_depth: Option<i64>,
    channels: Option<i64>,
    track_gain: Option<f64>,
    album_gain: Option<f64>,
    has_cover: bool,
    lyrics: Option<String>,
}

#[derive(FromRow)]
struct VideoRow {
    container: Option<String>,
    video_codec: Option<String>,
    audio_codec: Option<String>,
    pix_fmt: Option<String>,
    hdr: bool,
    bitrate: Option<i64>,
    audio_tracks: String,
    subtitle_tracks: String,
    chapters: String,
}

/// Everything known about one item, for the info panel.
async fn info(user: AuthUser, State(state): State<AppState>, Path((kind, id)): Path<(Kind, i64)>) -> ApiResult<Json<Details>> {
    user.require_scope("read")?;
    let mut details: Details = sqlx::query_as(
        "SELECT i.id, i.name, i.relative_path, l.id AS library_id, l.name AS library_name, i.media_type, i.size, i.modified, i.added_at, i.state, i.error,
            i.taken_at, i.date_source, i.width, i.height, i.duration, i.camera_make, i.camera_model, i.lens, i.iso, i.f_number, i.exposure,
            i.focal_length, i.lat, i.lon, i.place, i.country
         FROM media_items i JOIN media_libraries l ON i.library_id = l.id
         WHERE i.id = ? AND l.kind = ? AND (l.owner_id = ? OR l.shared = 1 OR EXISTS (SELECT 1 FROM media_album_items ai JOIN media_albums a ON a.id = ai.album_id LEFT JOIN media_album_members am ON am.album_id = a.id AND am.user_id = ? WHERE ai.item_id = i.id AND (a.owner_id = ? OR am.user_id IS NOT NULL)))",
    )
    .bind(id)
    .bind(kind.key())
    .bind(user.id)
    .bind(user.id)
    .bind(user.id)
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NotFound)?;
    details.audio = sqlx::query_as::<_, AudioRow>(
        "SELECT title, artist, album_artist, album, track_no, disc_no, year, genre, bitrate, sample_rate, bit_depth, channels,
            rg_track_gain AS track_gain, rg_album_gain AS album_gain, has_cover, lyrics FROM media_audio WHERE item_id = ?",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    let video: Option<VideoRow> = sqlx::query_as(
        "SELECT container, video_codec, audio_codec, pix_fmt, hdr, bitrate, audio_tracks, subtitle_tracks, chapters FROM media_video WHERE item_id = ?",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    details.video = video.map(|v| {
        let parse = |s: &str| serde_json::from_str::<Value>(s).unwrap_or(Value::Array(Vec::new()));
        serde_json::json!({
            "container": v.container, "videoCodec": v.video_codec, "audioCodec": v.audio_codec, "pixFmt": v.pix_fmt, "hdr": v.hdr,
            "bitrate": v.bitrate, "audioTracks": parse(&v.audio_tracks), "subtitleTracks": parse(&v.subtitle_tracks), "chapters": parse(&v.chapters),
        })
    });
    Ok(Json(details))
}

async fn movie_artwork(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, request: Request) -> ApiResult<Response> {
    let (video, _) = item_path(&state, &user, Kind::Movies, id).await?;
    for extension in ["jpg", "jpeg", "png", "webp"] {
        let artwork = video.with_extension(extension);
        let Ok(metadata) = tokio::fs::symlink_metadata(&artwork).await else { continue };
        if !metadata.is_file() || metadata.len() > 12 * 1024 * 1024 {
            continue;
        }
        if tokio::fs::canonicalize(&artwork).await.ok().as_ref() != Some(&artwork) {
            continue;
        }
        let mut response = files::serve_file(artwork, true, request).await?;
        response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
        return Ok(response);
    }
    Err(AppError::NotFound)
}

async fn probe(user: AuthUser, State(state): State<AppState>, Path((kind, id)): Path<(Kind, i64)>) -> ApiResult<Json<files::Probe>> {
    let (path, media_type) = item_path(&state, &user, kind, id).await?;
    if media_type == "image" {
        return Err(AppError::BadRequest("playback information is only available for video and audio".into()));
    }
    Ok(Json(files::probe_file(&path).await?))
}

#[derive(Deserialize)]
struct StreamQuery {
    #[serde(default)]
    start: f64,
}

async fn stream(user: AuthUser, State(state): State<AppState>, Path((kind, id)): Path<(Kind, i64)>, Query(query): Query<StreamQuery>) -> ApiResult<Response> {
    let (path, media_type) = item_path(&state, &user, kind, id).await?;
    if media_type == "image" {
        return Err(AppError::BadRequest("this item is an image".into()));
    }
    files::transcode_file(&state, path, query.start).await
}

#[derive(Deserialize)]
struct ItemChange {
    favorite: Option<bool>,
    position: Option<f64>,
}

async fn update_item(user: AuthUser, State(state): State<AppState>, Path((kind, id)): Path<(Kind, i64)>, Json(change): Json<ItemChange>) -> ApiResult<StatusCode> {
    user.require_scope("read")?;
    if change.favorite.is_none() && change.position.is_none() || change.position.is_some_and(|value| !value.is_finite() || !(0.0..=604_800.0).contains(&value)) {
        return Err(AppError::BadRequest("invalid media state update".into()));
    }
    let result = sqlx::query(
        "INSERT INTO media_state (user_id, item_id, favorite, position, played_at)
         SELECT ?, i.id, COALESCE(?, 0), COALESCE(?, 0.0), ? FROM media_items i JOIN media_libraries l ON i.library_id = l.id
         WHERE i.id = ? AND (i.media_type <> 'image' OR ? IS NULL) AND l.kind = ? AND (l.owner_id = ? OR l.shared = 1 OR EXISTS (SELECT 1 FROM media_album_items ai JOIN media_albums a ON a.id = ai.album_id LEFT JOIN media_album_members am ON am.album_id = a.id AND am.user_id = ? WHERE ai.item_id = i.id AND (a.owner_id = ? OR am.user_id IS NOT NULL)))
         ON CONFLICT (user_id, item_id) DO UPDATE SET favorite = COALESCE(?, media_state.favorite),
            position = COALESCE(?, media_state.position), played_at = COALESCE(excluded.played_at, media_state.played_at)",
    )
    .bind(user.id)
    .bind(change.favorite)
    .bind(change.position)
    .bind(change.position.map(|_| db::now()))
    .bind(id)
    .bind(change.position)
    .bind(kind.key())
    .bind(user.id)
    .bind(user.id)
    .bind(user.id)
    .bind(change.favorite)
    .bind(change.position)
    .execute(&state.db)
    .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// A 12-hour, read-only token that media players add as `?mt=` to media
/// addresses (thumbnails, files, streams), for players that cannot send headers.
async fn media_token(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<serde_json::Value>> {
    user.require_scope("read")?;
    let version: i64 = sqlx::query_scalar("SELECT session_version FROM users WHERE id = ?").bind(user.id).fetch_one(&state.db).await?;
    let expires = db::now() + 12 * 3600;
    Ok(Json(serde_json::json!({ "token": state.keys.media_token(&user, version, expires), "expiresAt": expires })))
}

// ---------------------------------------------------------------------------
// Engine health, settings and maintenance (administrators)
// ---------------------------------------------------------------------------

#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
struct Failure {
    id: i64,
    kind: String,
    path: String,
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EngineStatus {
    tools: media::tools::Tools,
    settings: media::Settings,
    pending: i64,
    ready: i64,
    failed: i64,
    /// Items with a problem worth a look, newest first (at most 25).
    failures: Vec<Failure>,
    busy_workers: usize,
    running_workers: usize,
    activity: media::Activity,
    watch: media::WatchStatus,
    cache_bytes: u64,
    /// `null` until the first geotagged photo was processed.
    places_loaded: Option<bool>,
    hardware: Option<media::hw::Report>,
    selected_encoder: Option<String>,
}

async fn engine_status(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<EngineStatus>> {
    user.require_admin()?;
    let counts: Vec<(i64, i64)> = sqlx::query_as("SELECT state, count(*) FROM media_items GROUP BY state").fetch_all(&state.db).await?;
    let count = |s: i64| counts.iter().find(|(k, _)| *k == s).map_or(0, |(_, n)| *n);
    let failures = sqlx::query_as(
        "SELECT i.id, l.kind, l.path || '/' || i.relative_path AS path, i.error FROM media_items i JOIN media_libraries l ON l.id = i.library_id
         WHERE i.error IS NOT NULL ORDER BY i.state DESC, i.id DESC LIMIT 25",
    )
    .fetch_all(&state.db)
    .await?;
    let cache = state.media.cache_dir.clone();
    let cache_bytes = tokio::task::spawn_blocking(move || worker::cache_size(&cache)).await.unwrap_or(0);
    let settings = state.media.settings();
    let hardware = state.media.hw.lock().await.clone();
    let selected_encoder = hardware.as_ref().and_then(|h| h.pick(&settings.hwaccel)).map(|a| a.key().to_owned());
    Ok(Json(EngineStatus {
        tools: state.media.tools(),
        settings,
        pending: count(0),
        ready: count(1),
        failed: count(2),
        failures,
        busy_workers: state.media.busy_workers(),
        running_workers: state.media.running_workers.load(std::sync::atomic::Ordering::SeqCst),
        activity: state.media.activity.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        watch: state.media.watch_status.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        cache_bytes,
        places_loaded: state.media.places_loaded(),
        hardware,
        selected_encoder,
    }))
}

async fn engine_settings(user: AuthUser, State(state): State<AppState>, Json(next): Json<media::Settings>) -> ApiResult<Json<media::Settings>> {
    user.require_admin()?;
    next.validate().map_err(AppError::BadRequest)?;
    let previous = state.media.settings();
    media::save_settings(&state.db, &next).await?;
    *state.media.settings.write().unwrap_or_else(|e| e.into_inner()) = next.clone();
    state.media.set_workers(next.workers);
    if previous.watch != next.watch {
        media::watch::request_rewatch(&state);
    }
    state.media.wake.notify_one();
    db::audit(&state.db, Some(&user.username), "media.engine_settings", None, None).await;
    Ok(Json(next))
}

#[derive(Serialize)]
struct Count {
    count: u64,
}

/// Queues failed items for another attempt.
async fn engine_retry(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Count>> {
    user.require_admin()?;
    let done = sqlx::query("UPDATE media_items SET state = 0, error = NULL, attempts = 0 WHERE state = 2").execute(&state.db).await?;
    state.media.wake.notify_one();
    Ok(Json(Count { count: done.rows_affected() }))
}

#[derive(Deserialize)]
struct Rebuild {
    library: Option<i64>,
}

/// Re-reads metadata and remakes thumbnails (all libraries, or one).
async fn engine_rebuild(user: AuthUser, State(state): State<AppState>, Json(input): Json<Rebuild>) -> ApiResult<Json<Count>> {
    user.require_admin()?;
    let done = sqlx::query("UPDATE media_items SET state = 0, error = NULL, attempts = 0 WHERE ? IS NULL OR library_id = ?")
        .bind(input.library)
        .bind(input.library)
        .execute(&state.db)
        .await?;
    state.media.wake.notify_one();
    db::audit(&state.db, Some(&user.username), "media.rebuild", None, None).await;
    Ok(Json(Count { count: done.rows_affected() }))
}

/// Checks the media tools and hardware encoders again (after installing drivers or packages).
async fn engine_check(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<EngineStatus>> {
    user.require_admin()?;
    let tools = tokio::task::spawn_blocking(media::tools::Tools::detect).await.map_err(|e| AppError::Internal(e.into()))?;
    *state.media.tools.write().unwrap_or_else(|e| e.into_inner()) = tools;
    let report = if tools.ffmpeg { Some(media::hw::detect().await) } else { None };
    *state.media.hw.lock().await = report;
    engine_status(user, State(state)).await
}

// ---------------------------------------------------------------------------
// Music queue
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MusicQueue {
    items: Vec<Item>,
    current_id: Option<i64>,
}

async fn queue_items(db: &sqlx::SqlitePool, owner: i64, ids: &[i64]) -> ApiResult<Vec<Item>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut query = QueryBuilder::<Sqlite>::new(ITEM_COLUMNS);
    query.push_bind(owner).push(" WHERE l.kind = 'music' AND (l.shared = 1 OR l.owner_id = ").push_bind(owner).push(") AND i.id IN (");
    let mut separated = query.separated(", ");
    for id in ids {
        separated.push_bind(id);
    }
    query.push(")");
    let rows: Vec<Item> = query.build_query_as().fetch_all(db).await?;
    let mut by_id: HashMap<_, _> = rows.into_iter().map(|item| (item.id, item)).collect();
    Ok(ids.iter().filter_map(|id| by_id.remove(id)).collect())
}

async fn queue(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<MusicQueue>> {
    user.require_scope("read")?;
    let saved: Option<(String, Option<i64>)> = sqlx::query_as("SELECT item_ids, current_id FROM music_queues WHERE user_id = ?").bind(user.id).fetch_optional(&state.db).await?;
    let Some((ids, current)) = saved else {
        return Ok(Json(MusicQueue { items: Vec::new(), current_id: None }));
    };
    let ids: Vec<i64> = serde_json::from_str(&ids).map_err(|err| AppError::Internal(err.into()))?;
    let items = queue_items(&state.db, user.id, &ids).await?;
    let current_id = current.filter(|id| items.iter().any(|item| item.id == *id));
    Ok(Json(MusicQueue { items, current_id }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QueueChange {
    item_ids: Vec<i64>,
    current_id: Option<i64>,
}

async fn save_queue(user: AuthUser, State(state): State<AppState>, Json(change): Json<QueueChange>) -> ApiResult<Json<MusicQueue>> {
    user.require_scope("read")?;
    let ids: HashSet<_> = change.item_ids.iter().copied().collect();
    if change.item_ids.len() > MAX_QUEUE_ITEMS || ids.len() != change.item_ids.len() || change.current_id.is_some_and(|id| !ids.contains(&id)) {
        return Err(AppError::BadRequest("a queue must contain at most 250 unique tracks and include its active track".into()));
    }
    let items = queue_items(&state.db, user.id, &change.item_ids).await?;
    if items.len() != ids.len() {
        return Err(AppError::NotFound);
    }
    let serialized = serde_json::to_string(&change.item_ids).map_err(|err| AppError::Internal(err.into()))?;
    sqlx::query(
        "INSERT INTO music_queues (user_id, item_ids, current_id) VALUES (?, ?, ?)
         ON CONFLICT(user_id) DO UPDATE SET item_ids = excluded.item_ids, current_id = excluded.current_id",
    )
    .bind(user.id)
    .bind(serialized)
    .bind(change.current_id)
    .execute(&state.db)
    .await?;
    Ok(Json(MusicQueue { items, current_id: change.current_id }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Extension,
        body::{Body, to_bytes},
        extract::ConnectInfo,
    };
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde_json::{Value, json};
    use std::{
        collections::HashSet,
        net::SocketAddr,
        time::{Duration, SystemTime},
    };
    use tower::ServiceExt;

    async fn request(
        app: &Router,
        method: &str,
        path: &str,
        cookie: &str,
        body: Option<Value>,
        range: Option<&str>,
    ) -> Response {
        let mut req = Request::builder()
            .method(method)
            .uri(format!("/api/v1{path}"));
        if !cookie.is_empty() {
            req = req.header(header::COOKIE, cookie);
        }
        if let Some(range) = range {
            req = req.header(header::RANGE, range);
        }
        let body = body.map_or_else(Body::empty, |value| Body::from(value.to_string()));
        app.clone()
            .oneshot(
                req.header(header::CONTENT_TYPE, "application/json")
                    .body(body)
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    async fn response_json(response: Response, status: StatusCode) -> Value {
        let actual = response.status();
        let bytes = to_bytes(response.into_body(), 128 * 1024).await.unwrap();
        assert_eq!(actual, status, "{}", String::from_utf8_lossy(&bytes));
        serde_json::from_slice(&bytes).unwrap()
    }

    async fn login(app: &Router, username: &str) -> String {
        let response = request(
            app,
            "POST",
            "/auth/login",
            "",
            Some(json!({
                "username": username, "password": "Feather-media-local-fixture!",
            })),
            None,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned()
    }

    async fn scan_folder(app: &Router, kind: &str, dir: &str, cookie: &str, shared: bool) {
        let library = response_json(
            request(
                app,
                "POST",
                &format!("/media/{kind}/libraries"),
                cookie,
                Some(json!({
                    "name": kind, "path": dir, "shared": shared,
                })),
                None,
            )
            .await,
            StatusCode::CREATED,
        )
        .await;
        let id = library["id"].as_i64().unwrap();
        let run = response_json(
            request(
                app,
                "POST",
                &format!("/media/{kind}/libraries/{id}/scan"),
                cookie,
                None,
                None,
            )
            .await,
            StatusCode::ACCEPTED,
        )
        .await;
        let job = run["jobId"].as_str().unwrap();
        for _ in 0..200 {
            let result = response_json(
                request(app, "GET", &format!("/jobs/{job}"), cookie, None, None).await,
                StatusCode::OK,
            )
            .await;
            if result["job"]["state"] != "running" {
                assert_eq!(result["job"]["state"], "succeeded", "{result}");
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("scan did not finish");
    }

    #[tokio::test]
    async fn native_apps_index_real_files_and_enforce_account_access() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("feather-media-{}-{nonce}", std::process::id()));
        let storage = dir.join("data");
        for folder in ["Photos", "Music", "Movies", "Bookmarks"] {
            fs::create_dir_all(storage.join(folder)).unwrap();
        }
        let png = STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+j0uoAAAAASUVORK5CYII=").unwrap();
        fs::write(storage.join("Photos").join("Ocean.PNG"), &png).unwrap();
        fs::write(storage.join("Photos").join(".private.png"), &png).unwrap();
        fs::write(storage.join("Photos").join("excluded.txt"), b"text").unwrap();
        let mut wav = b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x02\0\0\0".to_vec();
        wav.extend([0_u8; 2]);
        fs::write(storage.join("Music").join("Note.wav"), wav).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(storage.join("Photos"), storage.join("Music").join("linked"))
            .unwrap();
        let cfg = crate::config::Config {
            data_dir: dir.clone(),
            files_root: storage.clone(),
            ..Default::default()
        };
        let pool = db::connect(&cfg).await.unwrap();
        let hash = crate::auth::hash_password("Feather-media-local-fixture!".into())
            .await
            .unwrap();
        for (username, role) in [("owner", "admin"), ("guest", "member")] {
            sqlx::query(
                "INSERT INTO users (username,password_hash,role,created_at) VALUES (?,?,?,1)",
            )
            .bind(username)
            .bind(&hash)
            .bind(role)
            .execute(&pool)
            .await
            .unwrap();
        }
        let state = AppState::new(
            cfg,
            pool.clone(),
            crate::auth::load_or_create_keys(&dir).unwrap(),
            crate::api::telemetry::spawn_sampler(Duration::from_secs(1)),
            None,
            reqwest::Client::new(),
        );
        let app = Router::new()
            .nest("/api/v1", crate::api::router())
            .layer(Extension(ConnectInfo(
                "127.0.0.1:41200".parse::<SocketAddr>().unwrap(),
            )))
            .with_state(state);
        let owner = login(&app, "owner").await;
        let guest = login(&app, "guest").await;
        assert_eq!(
            request(&app, "GET", "/media/gallery/libraries", "", None, None)
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            request(
                &app,
                "POST",
                "/media/gallery/libraries",
                &guest,
                Some(json!({
                    "name": "Shared", "path": "/Photos", "shared": true,
                })),
                None
            )
            .await
            .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            request(
                &app,
                "POST",
                "/media/gallery/libraries",
                &owner,
                Some(json!({
                    "name": "Invalid", "path": "/Photos/../Music",
                })),
                None
            )
            .await
            .status(),
            StatusCode::BAD_REQUEST
        );

        scan_folder(&app, "gallery", "/Photos", &owner, false).await;
        scan_folder(&app, "music", "/Music", &owner, true).await;
        scan_folder(&app, "movies", "/Movies", &owner, false).await;
        let page = response_json(
            request(
                &app,
                "GET",
                "/media/gallery/items?q=ocean",
                &owner,
                None,
                None,
            )
            .await,
            StatusCode::OK,
        )
        .await;
        let image_id = page["items"][0]["id"].as_i64().unwrap();
        assert_eq!(page["items"].as_array().unwrap().len(), 1);
        let private = response_json(
            request(&app, "GET", "/media/gallery/items", &guest, None, None).await,
            StatusCode::OK,
        )
        .await;
        assert!(private["items"].as_array().unwrap().is_empty());
        let url = format!("/media/gallery/items/{image_id}/file");
        assert_eq!(
            request(&app, "GET", &url, &guest, None, None)
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        let range = request(&app, "GET", &url, &owner, None, Some("bytes=0-7")).await;
        assert_eq!(range.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            to_bytes(range.into_body(), 16).await.unwrap().as_ref(),
            &png[..8]
        );
        let set = request(
            &app,
            "PUT",
            &format!("/media/gallery/items/{image_id}/state"),
            &owner,
            Some(json!({"favorite": true})),
            None,
        )
        .await;
        assert_eq!(set.status(), StatusCode::NO_CONTENT);
        let favorites = response_json(
            request(
                &app,
                "GET",
                "/media/gallery/items?favorite=true",
                &owner,
                None,
                None,
            )
            .await,
            StatusCode::OK,
        )
        .await;
        assert_eq!(favorites["items"][0]["id"], image_id);
        fs::remove_file(storage.join("Photos").join("Ocean.PNG")).unwrap();
        assert_eq!(
            request(&app, "GET", &url, &owner, None, None)
                .await
                .status(),
            StatusCode::NOT_FOUND
        );

        let shared = response_json(
            request(&app, "GET", "/media/music/items", &guest, None, None).await,
            StatusCode::OK,
        )
        .await;
        let track_id = shared["items"][0]["id"].as_i64().unwrap();
        let fixture = request(
            &app,
            "GET",
            &format!("/media/music/items/{track_id}/file"),
            &guest,
            None,
            Some("bytes=0-3"),
        )
        .await;
        assert_eq!(fixture.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            to_bytes(fixture.into_body(), 16).await.unwrap().as_ref(),
            b"RIFF"
        );
        let saved = response_json(
            request(
                &app,
                "PUT",
                "/media/music/queue",
                &guest,
                Some(json!({"itemIds":[track_id],"currentId":track_id})),
                None,
            )
            .await,
            StatusCode::OK,
        )
        .await;
        assert_eq!(saved["currentId"], track_id);
        let other = response_json(
            request(&app, "GET", "/media/music/queue", &owner, None, None).await,
            StatusCode::OK,
        )
        .await;
        assert!(other["items"].as_array().unwrap().is_empty());
        let own = response_json(
            request(&app, "GET", "/media/music/queue", &guest, None, None).await,
            StatusCode::OK,
        )
        .await;
        assert_eq!(own["currentId"], track_id);
        assert_eq!(
            request(
                &app,
                "PUT",
                "/files/bookmarks",
                &owner,
                Some(json!({"path": "/Bookmarks", "saved":true})),
                None
            )
            .await
            .status(),
            StatusCode::NO_CONTENT
        );
        let bookmarks = response_json(
            request(&app, "GET", "/files/bookmarks", &owner, None, None).await,
            StatusCode::OK,
        )
        .await;
        assert_eq!(bookmarks, json!(["/Bookmarks"]));
        let other_bookmarks = response_json(
            request(&app, "GET", "/files/bookmarks", &guest, None, None).await,
            StatusCode::OK,
        )
        .await;
        assert_eq!(other_bookmarks, json!([]));

        drop(app);
        pool.close().await;
        drop(pool);
        db::remove_test_dir(&dir).await;
    }

    /// Little-endian TIFF/EXIF block with camera, exposure, capture time, GPS
    /// and orientation 6 (rotate 90° clockwise), like a phone photo.
    fn exif_block() -> Vec<u8> {
        type Entry = (u16, u16, u32, Vec<u8>);
        fn ascii(s: &str) -> Vec<u8> {
            let mut v = s.as_bytes().to_vec();
            v.push(0);
            v
        }
        fn rational(parts: &[(u32, u32)]) -> Vec<u8> {
            parts.iter().flat_map(|(n, d)| n.to_le_bytes().into_iter().chain(d.to_le_bytes())).collect()
        }
        fn size(entries: &[Entry]) -> u32 {
            2 + 12 * entries.len() as u32 + 4 + entries.iter().map(|e| if e.3.len() > 4 { (e.3.len() as u32 + 1) & !1 } else { 0 }).sum::<u32>()
        }
        fn ifd(entries: &[Entry], start: u32) -> Vec<u8> {
            let mut head = (entries.len() as u16).to_le_bytes().to_vec();
            let mut data = Vec::new();
            let data_start = start + 2 + 12 * entries.len() as u32 + 4;
            for (tag, ty, count, payload) in entries {
                head.extend(tag.to_le_bytes());
                head.extend(ty.to_le_bytes());
                head.extend(count.to_le_bytes());
                if payload.len() <= 4 {
                    let mut inline = payload.clone();
                    inline.resize(4, 0);
                    head.extend(inline);
                } else {
                    head.extend((data_start + data.len() as u32).to_le_bytes());
                    data.extend(payload);
                    if data.len() % 2 == 1 {
                        data.push(0);
                    }
                }
            }
            head.extend(0u32.to_le_bytes());
            head.extend(data);
            head
        }
        let ptr = |v: u32| v.to_le_bytes().to_vec();
        let mut ifd0: Vec<Entry> = vec![
            (0x010F, 2, 8, ascii("Feather")),
            (0x0110, 2, 9, ascii("Test Cam")),
            (0x0112, 3, 1, 6u16.to_le_bytes().to_vec()),
            (0x8769, 4, 1, ptr(0)),
            (0x8825, 4, 1, ptr(0)),
        ];
        let exif: Vec<Entry> = vec![
            (0x829A, 5, 1, rational(&[(1, 250)])),
            (0x829D, 5, 1, rational(&[(28, 10)])),
            (0x8827, 3, 1, 200u16.to_le_bytes().to_vec()),
            (0x9003, 2, 20, ascii("2023:07:14 18:30:05")),
            (0x920A, 5, 1, rational(&[(50, 1)])),
            (0xA434, 2, 12, ascii("Feather 50mm")),
        ];
        let gps: Vec<Entry> = vec![
            (0x0001, 2, 2, ascii("N")),
            (0x0002, 5, 3, rational(&[(38, 1), (43, 1), (2, 1)])),
            (0x0003, 2, 2, ascii("W")),
            (0x0004, 5, 3, rational(&[(9, 1), (8, 1), (22, 1)])),
        ];
        let exif_at = 8 + size(&ifd0);
        let gps_at = exif_at + size(&exif);
        ifd0[3].3 = ptr(exif_at);
        ifd0[4].3 = ptr(gps_at);
        let mut tiff = b"II*\0".to_vec();
        tiff.extend(8u32.to_le_bytes());
        tiff.extend(ifd(&ifd0, 8));
        tiff.extend(ifd(&exif, exif_at));
        tiff.extend(ifd(&gps, gps_at));
        tiff
    }

    fn jpeg_with_exif(width: u32, height: u32) -> Vec<u8> {
        let img = image::RgbImage::from_fn(width, height, |x, _| image::Rgb([(x * 4) as u8, 120, 200]));
        let mut plain = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut plain, 90).encode_image(&img).unwrap();
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend(exif_block());
        let mut out = plain[..2].to_vec();
        out.extend([0xFF, 0xE1]);
        out.extend(((app1.len() + 2) as u16).to_be_bytes());
        out.extend(app1);
        out.extend(&plain[2..]);
        out
    }

    async fn wait_until_processed(app: &Router, cookie: &str) -> Value {
        for _ in 0..400 {
            let status = response_json(request(app, "GET", "/media/engine", cookie, None, None).await, StatusCode::OK).await;
            if status["pending"] == 0 && status["busyWorkers"] == 0 {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("media items were not processed in time");
    }

    #[tokio::test]
    async fn engine_reads_metadata_makes_thumbnails_and_follows_moves() {
        use lofty::{
            config::WriteOptions,
            picture::{MimeType, Picture, PictureType},
            tag::{Accessor, ItemKey, Tag, TagExt, TagType},
        };
        let _ = rustls::crypto::ring::default_provider().install_default();
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("feather-engine-{}-{nonce}", std::process::id()));
        let storage = dir.join("data");
        let geonames = dir.join("geonames");
        for folder in ["Photos/2023", "Music/Night Songs"] {
            fs::create_dir_all(storage.join(folder)).unwrap();
        }
        fs::create_dir_all(&geonames).unwrap();
        fs::write(geonames.join("countryInfo.txt"), "PT\tPRT\t620\tPO\tPortugal\n").unwrap();
        fs::write(geonames.join("admin1CodesASCII.txt"), "PT.14\tLisbon\tLisbon\t2267056\n").unwrap();
        fs::write(geonames.join("cities1000.txt"), "2267057\tLisbon\tLisbon\t\t38.72509\t-9.1498\tP\tPPLC\tPT\t\t14\t\t\t\t517802\n").unwrap();

        // A landscape JPEG stored sideways (orientation 6) shows as portrait.
        fs::write(storage.join("Photos/2023/IMG_2041.jpg"), jpeg_with_exif(64, 32)).unwrap();
        // A large PNG without metadata gets resized thumbnails.
        let big = image::RgbImage::from_fn(2000, 1000, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 40]));
        big.save(storage.join("Photos/Panorama.png")).unwrap();

        // A tagged track with an embedded cover.
        let track = storage.join("Music/Night Songs/03 Blue Hour.wav");
        let mut wav = b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x02\0\0\0".to_vec();
        wav.extend([0_u8; 2]);
        fs::write(&track, wav).unwrap();
        let mut cover = Vec::new();
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(600, 600, image::Rgb([30, 60, 90])))
            .write_to(&mut std::io::Cursor::new(&mut cover), image::ImageFormat::Png)
            .unwrap();
        let mut tag = Tag::new(TagType::Id3v2);
        tag.set_title("Blue Hour".into());
        tag.set_artist("Ana Moura".into());
        tag.set_album("Night Songs".into());
        tag.insert_text(ItemKey::AlbumArtist, "Ana Moura".into());
        tag.set_track(3);
        tag.set_genre("Fado".into());
        tag.push_picture(Picture::new_unchecked(PictureType::CoverFront, Some(MimeType::Png), None, cover));
        tag.save_to_path(&track, WriteOptions::default()).unwrap();

        let cfg = crate::config::Config { data_dir: dir.clone(), files_root: storage.clone(), geonames_dir: geonames, ..Default::default() };
        let pool = db::connect(&cfg).await.unwrap();
        let hash = crate::auth::hash_password("Feather-media-local-fixture!".into()).await.unwrap();
        sqlx::query("INSERT INTO users (username,password_hash,role,created_at) VALUES ('owner',?,'admin',1)").bind(&hash).execute(&pool).await.unwrap();
        let state = AppState::new(
            cfg,
            pool.clone(),
            crate::auth::load_or_create_keys(&dir).unwrap(),
            crate::api::telemetry::spawn_sampler(Duration::from_secs(1)),
            None,
            reqwest::Client::new(),
        );
        // No vips or FFmpeg here: photos go through the in-process decoder.
        state.media.set_workers(1);
        crate::media::worker::spawn(state.clone());
        let app = Router::new()
            .nest("/api/v1", crate::api::router())
            .layer(Extension(ConnectInfo("127.0.0.1:41201".parse::<SocketAddr>().unwrap())))
            .with_state(state.clone());
        let owner = login(&app, "owner").await;
        scan_folder(&app, "gallery", "/Photos", &owner, false).await;
        scan_folder(&app, "music", "/Music", &owner, false).await;
        let status = wait_until_processed(&app, &owner).await;
        assert_eq!(status["ready"], 3, "{status}");
        assert_eq!(status["failed"], 0, "{status}");

        // Gallery: newest capture first; the EXIF photo is from 2023, the PNG uses its file date (now).
        let page = response_json(request(&app, "GET", "/media/gallery/items", &owner, None, None).await, StatusCode::OK).await;
        let items = page["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["name"], "Panorama.png");
        assert_eq!(items[0]["dateSource"], "file");
        assert_eq!((items[0]["width"].as_i64(), items[0]["height"].as_i64()), (Some(2000), Some(1000)));
        let photo = &items[1];
        assert_eq!(photo["name"], "IMG_2041.jpg");
        assert_eq!(photo["takenAt"], 1_689_359_405, "{photo}");
        assert_eq!(photo["dateSource"], "exif");
        assert_eq!((photo["width"].as_i64(), photo["height"].as_i64()), (Some(32), Some(64)));
        assert_eq!(photo["place"], "Lisbon, Portugal");
        let id = photo["id"].as_i64().unwrap();
        let version = photo["thumb"].as_i64().unwrap();

        let details = response_json(request(&app, "GET", &format!("/media/gallery/items/{id}/info"), &owner, None, None).await, StatusCode::OK).await;
        assert_eq!(details["cameraMake"], "Feather");
        assert_eq!(details["cameraModel"], "Test Cam");
        assert_eq!(details["lens"], "Feather 50mm");
        assert_eq!(details["iso"], 200);
        assert_eq!(details["fNumber"], 2.8);
        assert_eq!(details["exposure"], "1/250");
        assert_eq!(details["focalLength"], 50.0);
        assert!((details["lat"].as_f64().unwrap() - 38.7172).abs() < 0.001, "{details}");
        assert!((details["lon"].as_f64().unwrap() + 9.1394).abs() < 0.001, "{details}");

        // The thumbnail is upright (portrait) and cacheable for a year at its version.
        let thumb = request(&app, "GET", &format!("/media/gallery/items/{id}/thumb?size=thumb&v={version}"), &owner, None, None).await;
        assert_eq!(thumb.status(), StatusCode::OK);
        assert_eq!(thumb.headers()[header::CACHE_CONTROL], "private, max-age=31536000, immutable");
        assert_eq!(thumb.headers()[header::CONTENT_TYPE], "image/jpeg");
        let bytes = to_bytes(thumb.into_body(), 1 << 20).await.unwrap();
        let decoded = image::load_from_memory(&bytes).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (32, 64));
        let pano_id = items[0]["id"].as_i64().unwrap();
        let preview = request(&app, "GET", &format!("/media/gallery/items/{pano_id}/thumb?size=preview"), &owner, None, None).await;
        assert_eq!(preview.headers()[header::CACHE_CONTROL], "private, no-cache");
        let preview = image::load_from_memory(&to_bytes(preview.into_body(), 4 << 20).await.unwrap()).unwrap();
        assert_eq!((preview.width(), preview.height()), (1440, 720));
        let small = request(&app, "GET", &format!("/media/gallery/items/{pano_id}/thumb"), &owner, None, None).await;
        let small = image::load_from_memory(&to_bytes(small.into_body(), 1 << 20).await.unwrap()).unwrap();
        assert_eq!((small.width(), small.height()), (360, 180));

        // Search reaches places, cameras and words in file names.
        for (q, expected) in [("lisbon", 1), ("test cam", 1), ("2041", 1), ("portugal pano", 0)] {
            let found = response_json(request(&app, "GET", &format!("/media/gallery/items?q={}", q.replace(' ', "%20")), &owner, None, None).await, StatusCode::OK).await;
            assert_eq!(found["items"].as_array().unwrap().len(), expected, "search {q}: {found}");
        }

        // Music tags and cover art.
        let music = response_json(request(&app, "GET", "/media/music/items?sort=album", &owner, None, None).await, StatusCode::OK).await;
        let song = &music["items"][0];
        assert_eq!(song["title"], "Blue Hour");
        assert_eq!(song["artist"], "Ana Moura");
        assert_eq!(song["albumArtist"], "Ana Moura");
        assert_eq!(song["album"], "Night Songs");
        assert_eq!(song["trackNo"], 3);
        assert_eq!(song["genre"], "Fado");
        assert!(song["thumb"].as_i64().is_some(), "{song}");
        let song_id = song["id"].as_i64().unwrap();
        let song_info = response_json(request(&app, "GET", &format!("/media/music/items/{song_id}/info"), &owner, None, None).await, StatusCode::OK).await;
        assert_eq!(song_info["audio"]["hasCover"], true);
        assert_eq!(song_info["audio"]["sampleRate"], 8000);
        let found = response_json(request(&app, "GET", "/media/music/items?q=moura", &owner, None, None).await, StatusCode::OK).await;
        assert_eq!(found["items"].as_array().unwrap().len(), 1);

        // Moving a favourite keeps its id, favourite flag and thumbnail.
        assert_eq!(request(&app, "PUT", &format!("/media/gallery/items/{id}/state"), &owner, Some(json!({"favorite": true})), None).await.status(), StatusCode::NO_CONTENT);
        fs::create_dir_all(storage.join("Photos/Lisbon trip")).unwrap();
        fs::rename(storage.join("Photos/2023/IMG_2041.jpg"), storage.join("Photos/Lisbon trip/Sunset.jpg")).unwrap();
        let library = response_json(request(&app, "GET", "/media/gallery/libraries", &owner, None, None).await, StatusCode::OK).await;
        let library_id = library[0]["id"].as_i64().unwrap();
        let stats = crate::media::indexer::scan(&state, library_id).await.unwrap();
        assert_eq!((stats.total, stats.added, stats.moved, stats.removed), (2, 0, 1, 0), "{stats:?}");
        let favorites = response_json(request(&app, "GET", "/media/gallery/items?favorite=true", &owner, None, None).await, StatusCode::OK).await;
        assert_eq!(favorites["items"][0]["id"], id);
        assert_eq!(favorites["items"][0]["name"], "Sunset.jpg");
        assert_eq!(favorites["items"][0]["thumb"], version);

        // Editing a file queues it again and bumps the thumbnail version.
        fs::write(storage.join("Photos/Lisbon trip/Sunset.jpg"), jpeg_with_exif(80, 40)).unwrap();
        let stats = crate::media::indexer::scan(&state, library_id).await.unwrap();
        assert_eq!(stats.changed, 1, "{stats:?}");
        wait_until_processed(&app, &owner).await;
        let info = response_json(request(&app, "GET", &format!("/media/gallery/items/{id}/info"), &owner, None, None).await, StatusCode::OK).await;
        assert_eq!((info["width"].as_i64(), info["height"].as_i64()), (Some(40), Some(80)));
        let old_thumb = crate::media::thumbs::path(&state.media.cache_dir, id, version, crate::media::thumbs::Size::Thumb);
        assert!(!old_thumb.exists(), "the previous thumbnail version is deleted");

        // Removing the file removes the item; the cache sweep clears its thumbnails.
        fs::remove_file(storage.join("Photos/Lisbon trip/Sunset.jpg")).unwrap();
        let stats = crate::media::indexer::scan(&state, library_id).await.unwrap();
        assert_eq!(stats.removed, 1);
        assert!(crate::media::worker::sweep_cache(&state).await.unwrap() >= 2);
        assert_eq!(request(&app, "GET", &format!("/media/gallery/items/{id}/thumb"), &owner, None, None).await.status(), StatusCode::NOT_FOUND);

        drop(app);
        drop(state);
        pool.close().await;
        drop(pool);
        db::remove_test_dir(&dir).await;
    }

    fn motion_jpeg() -> Vec<u8> {
        let mut jpeg = jpeg_with_exif(48, 48);
        // A comment segment with the XMP marker and padding, as phones write.
        let mut com = b"<x:xmpmeta GCamera:MotionPhoto=\"1\"/>".to_vec();
        com.resize(2000, b' ');
        let mut seg = vec![0xFF, 0xFE];
        seg.extend(((com.len() + 2) as u16).to_be_bytes());
        seg.extend(com);
        jpeg.splice(2..2, seg);
        jpeg.extend([0, 0, 0, 0x18]);
        jpeg.extend(b"ftypmp42\0\0\0\0mp42isom");
        jpeg.extend([7u8; 64]);
        jpeg
    }

    async fn json_ok(app: &Router, method: &str, path: &str, cookie: &str, body: Option<Value>) -> Value {
        let response = request(app, method, path, cookie, body, None).await;
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 4 << 20).await.unwrap();
        assert!(status.is_success(), "{method} {path} -> {status}: {}", String::from_utf8_lossy(&bytes));
        if bytes.is_empty() { Value::Null } else { serde_json::from_slice(&bytes).unwrap() }
    }

    fn names(page: &Value) -> Vec<String> {
        let mut v: Vec<String> = page["items"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap().to_owned()).collect();
        v.sort();
        v
    }

    #[tokio::test]
    async fn gallery_albums_sharing_bin_edits_and_public_links() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("feather-gallery-{}-{nonce}", std::process::id()));
        let storage = dir.join("data");
        let photos = storage.join("Photos");
        let geonames = dir.join("geonames");
        fs::create_dir_all(&photos).unwrap();
        fs::create_dir_all(&geonames).unwrap();
        fs::write(geonames.join("countryInfo.txt"), "PT\tPRT\t620\tPO\tPortugal\n").unwrap();
        fs::write(geonames.join("admin1CodesASCII.txt"), "PT.14\tLisbon\tLisbon\t2267056\n").unwrap();
        fs::write(geonames.join("cities1000.txt"), "2267057\tLisbon\tLisbon\t\t38.72509\t-9.1498\tP\tPPLC\tPT\t\t14\t\t\t\t517802\n").unwrap();
        let a = jpeg_with_exif(64, 32);
        fs::write(photos.join("A.jpg"), &a).unwrap();
        fs::write(photos.join("A copy.jpg"), &a).unwrap();
        fs::write(photos.join("B.jpg"), jpeg_with_exif(128, 64)).unwrap();
        fs::write(photos.join("Live.jpg"), jpeg_with_exif(40, 30)).unwrap();
        fs::write(photos.join("Live.mov"), b"\0\0\0\x14ftypqt  \0\0\0\0qt  ").unwrap();
        fs::write(photos.join("Motion.jpg"), motion_jpeg()).unwrap();

        let cfg = crate::config::Config { data_dir: dir.clone(), files_root: storage.clone(), geonames_dir: geonames, ..Default::default() };
        let pool = db::connect(&cfg).await.unwrap();
        let hash = crate::auth::hash_password("Feather-media-local-fixture!".into()).await.unwrap();
        for (username, role) in [("owner", "admin"), ("friend", "member")] {
            sqlx::query("INSERT INTO users (username,password_hash,role,created_at) VALUES (?,?,?,1)").bind(username).bind(&hash).bind(role).execute(&pool).await.unwrap();
        }
        let state = AppState::new(cfg, pool.clone(), crate::auth::load_or_create_keys(&dir).unwrap(), crate::api::telemetry::spawn_sampler(Duration::from_secs(1)), None, reqwest::Client::new());
        state.media.set_workers(2);
        crate::media::worker::spawn(state.clone());
        let app = Router::new()
            .nest("/api/v1", crate::api::router())
            .layer(Extension(ConnectInfo("127.0.0.1:41202".parse::<SocketAddr>().unwrap())))
            .with_state(state.clone());
        let owner = login(&app, "owner").await;
        let friend = login(&app, "friend").await;
        scan_folder(&app, "gallery", "/Photos", &owner, false).await;
        wait_until_processed(&app, &owner).await;
        let g = "/media/gallery";

        // Timeline: the Live Photo clip is folded into its photo.
        let all = json_ok(&app, "GET", &format!("{g}/browse"), &owner, None).await;
        assert_eq!(names(&all), ["A copy.jpg", "A.jpg", "B.jpg", "Live.jpg", "Motion.jpg"]);
        let id = |n: &str| all["items"].as_array().unwrap().iter().find(|i| i["name"] == n).unwrap()["id"].as_i64().unwrap();
        let (ia, icopy, ib, ilive, imotion) = (id("A.jpg"), id("A copy.jpg"), id("B.jpg"), id("Live.jpg"), id("Motion.jpg"));
        let live = all["items"].as_array().unwrap().iter().find(|i| i["id"] == ilive).unwrap();
        assert!(live["liveVideoId"].as_i64().is_some(), "{live}");
        assert_eq!(all["items"].as_array().unwrap().iter().find(|i| i["id"] == imotion).unwrap()["motion"], true);
        let clip = request(&app, "GET", &format!("{g}/items/{imotion}/motion"), &owner, None, Some("bytes=0-11")).await;
        assert_eq!(clip.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(&to_bytes(clip.into_body(), 64).await.unwrap()[4..12], b"ftypmp42");

        // Timeline buckets, explore and filters.
        let buckets = json_ok(&app, "GET", &format!("{g}/timeline"), &owner, None).await;
        assert!(buckets.as_array().unwrap().iter().any(|b| b["year"] == 2023 && b["month"] == 7 && b["count"] == 5), "{buckets}");
        let explore = json_ok(&app, "GET", &format!("{g}/explore"), &owner, None).await;
        assert_eq!(explore["places"][0]["label"], "Lisbon, Portugal");
        assert_eq!(explore["places"][0]["count"], 5);
        assert_eq!(explore["cameras"][0]["label"], "Feather Test Cam");
        assert_eq!(explore["kinds"]["motion"], 2);
        let lisbon = json_ok(&app, "GET", &format!("{g}/browse?place=Lisbon%2C%20Portugal&media=motion"), &owner, None).await;
        assert_eq!(names(&lisbon), ["Live.jpg", "Motion.jpg"]);
        let points = json_ok(&app, "GET", &format!("{g}/map?bbox=38,-10,39,-9"), &owner, None).await;
        assert_eq!(points.as_array().unwrap().len(), 5);

        // Duplicates: exact copy and a resized copy.
        let dupes = json_ok(&app, "GET", &format!("{g}/duplicates"), &owner, None).await;
        let groups = dupes["groups"].as_array().unwrap();
        assert_eq!(groups[0]["kind"], "exact");
        let exact: HashSet<i64> = groups[0]["items"].as_array().unwrap().iter().map(|i| i["id"].as_i64().unwrap()).collect();
        assert_eq!(exact, [ia, icopy].into_iter().collect());
        assert!(groups.iter().any(|gr| gr["kind"] == "similar" && gr["items"].as_array().unwrap().iter().any(|i| i["id"] == ib)), "{dupes}");

        // Albums: a friend sees only what is in an album shared with them.
        let album = json_ok(&app, "POST", &format!("{g}/albums"), &owner, Some(json!({"name": "Lisbon", "itemIds": [ia, imotion]}))).await["id"].as_i64().unwrap();
        assert_eq!(request(&app, "GET", &format!("/media/gallery/items/{ia}/thumb"), &friend, None, None).await.status(), StatusCode::NOT_FOUND);
        json_ok(&app, "PUT", &format!("{g}/albums/{album}/members"), &owner, Some(json!([{"userId": 2, "role": "viewer"}]))).await;
        let shared = json_ok(&app, "GET", &format!("{g}/albums"), &friend, None).await;
        assert_eq!(shared[0]["name"], "Lisbon");
        assert_eq!(shared[0]["role"], "viewer");
        assert_eq!(shared[0]["count"], 2);
        assert_eq!(names(&json_ok(&app, "GET", &format!("{g}/browse?album={album}"), &friend, None).await), ["A.jpg", "Motion.jpg"]);
        assert_eq!(request(&app, "GET", &format!("/media/gallery/items/{ia}/thumb"), &friend, None, None).await.status(), StatusCode::OK);
        assert_eq!(request(&app, "GET", &format!("/media/gallery/items/{ib}/thumb"), &friend, None, None).await.status(), StatusCode::NOT_FOUND);
        assert_eq!(request(&app, "POST", &format!("{g}/albums/{album}/items"), &friend, Some(json!({"ids": [ia]})), None).await.status(), StatusCode::FORBIDDEN);
        assert_eq!(request(&app, "PUT", &format!("{g}/items/{ia}/meta"), &friend, Some(json!({"rating": 5})), None).await.status(), StatusCode::FORBIDDEN);
        assert!(json_ok(&app, "GET", &format!("{g}/browse"), &friend, None).await["items"].as_array().unwrap().is_empty());

        // Smart album from rules.
        let smart = json_ok(&app, "POST", &format!("{g}/albums"), &owner, Some(json!({"name": "Test Cam 2023", "rules": {"match": "all", "rules": [{"field": "camera", "value": "test cam"}, {"field": "year", "value": 2023}, {"field": "type", "value": "motion"}]}}))).await["id"].as_i64().unwrap();
        assert_eq!(names(&json_ok(&app, "GET", &format!("{g}/browse?album={smart}"), &owner, None).await), ["Live.jpg", "Motion.jpg"]);
        assert_eq!(request(&app, "POST", &format!("{g}/albums"), &owner, Some(json!({"name": "Bad", "rules": {"match": "all", "rules": [{"field": "path", "value": "/"}]}})), None).await.status(), StatusCode::BAD_REQUEST);

        // Bulk actions, ratings, tags and search.
        json_ok(&app, "POST", &format!("{g}/bulk"), &owner, Some(json!({"ids": [ia, ib], "action": "favorite", "value": true}))).await;
        assert_eq!(names(&json_ok(&app, "GET", &format!("{g}/browse?view=favorites"), &owner, None).await), ["A.jpg", "B.jpg"]);
        json_ok(&app, "POST", &format!("{g}/bulk"), &owner, Some(json!({"ids": [ib], "action": "archive", "value": true}))).await;
        assert!(!names(&json_ok(&app, "GET", &format!("{g}/browse"), &owner, None).await).contains(&"B.jpg".to_owned()));
        assert_eq!(names(&json_ok(&app, "GET", &format!("{g}/browse?view=archive"), &owner, None).await), ["B.jpg"]);
        json_ok(&app, "POST", &format!("{g}/bulk"), &owner, Some(json!({"ids": [ia], "action": "tagAdd", "value": "Beach"}))).await;
        json_ok(&app, "PUT", &format!("{g}/items/{ia}/meta"), &owner, Some(json!({"rating": 4, "caption": "Sunset over the river"}))).await;
        assert_eq!(names(&json_ok(&app, "GET", &format!("{g}/browse?q=beach"), &owner, None).await), ["A.jpg"]);
        assert_eq!(names(&json_ok(&app, "GET", &format!("{g}/browse?q=river"), &owner, None).await), ["A.jpg"]);
        assert_eq!(names(&json_ok(&app, "GET", &format!("{g}/browse?rating=4"), &owner, None).await), ["A.jpg"]);
        let extra = json_ok(&app, "GET", &format!("{g}/items/{ia}/extra"), &owner, None).await;
        assert_eq!(extra["tags"], json!(["Beach"]));
        assert_eq!(extra["albums"][0]["name"], "Lisbon");
        assert_eq!(extra["canEdit"], true);

        // Manual date wins over a later re-read of the file.
        json_ok(&app, "PUT", &format!("{g}/items/{icopy}/meta"), &owner, Some(json!({"takenAt": 1_500_000_000}))).await;
        json_ok(&app, "POST", "/media/engine/rebuild", &owner, Some(json!({}))).await;
        wait_until_processed(&app, &owner).await;
        let info = json_ok(&app, "GET", &format!("/media/gallery/items/{icopy}/info"), &owner, None).await;
        assert_eq!(info["takenAt"], 1_500_000_000);

        // Hidden items need the password again.
        json_ok(&app, "POST", &format!("{g}/bulk"), &owner, Some(json!({"ids": [ilive], "action": "hide", "value": true}))).await;
        assert_eq!(request(&app, "GET", &format!("{g}/browse?view=hidden"), &owner, None, None).await.status(), StatusCode::FORBIDDEN);
        assert_eq!(request(&app, "POST", &format!("{g}/unlock"), &owner, Some(json!({"password": "wrong"})), None).await.status(), StatusCode::UNAUTHORIZED);
        json_ok(&app, "POST", &format!("{g}/unlock"), &owner, Some(json!({"password": "Feather-media-local-fixture!"}))).await;
        assert_eq!(names(&json_ok(&app, "GET", &format!("{g}/browse?view=hidden"), &owner, None).await), ["Live.jpg"]);

        // Recycle bin: files go to the Feather Files bin and come back with their album.
        json_ok(&app, "POST", &format!("{g}/bulk"), &owner, Some(json!({"ids": [ia], "action": "trash"}))).await;
        assert!(!photos.join("A.jpg").exists());
        assert_eq!(names(&json_ok(&app, "GET", &format!("{g}/browse?view=trash"), &owner, None).await), ["A.jpg"]);
        let rescan = crate::media::indexer::scan(&state, 1).await.unwrap();
        assert_eq!(rescan.removed, 0, "a binned item is kept by rescans");
        json_ok(&app, "POST", &format!("{g}/bulk"), &owner, Some(json!({"ids": [ia], "action": "restore"}))).await;
        assert!(photos.join("A.jpg").exists());
        assert_eq!(json_ok(&app, "GET", &format!("{g}/albums/{album}"), &owner, None).await["count"], 2);
        json_ok(&app, "POST", &format!("{g}/bulk"), &owner, Some(json!({"ids": [icopy], "action": "trash"}))).await;
        json_ok(&app, "POST", &format!("{g}/bulk"), &owner, Some(json!({"ids": [icopy], "action": "purge"}))).await;
        assert!(json_ok(&app, "GET", &format!("{g}/browse?view=trash"), &owner, None).await["items"].as_array().unwrap().is_empty());
        let bin: i64 = sqlx::query_scalar("SELECT count(*) FROM file_trash_items").fetch_one(&pool).await.unwrap();
        assert_eq!(bin, 0);

        // Edits: previews show them, the original stays, an export makes a new file.
        let before = fs::read(photos.join("A.jpg")).unwrap();
        json_ok(&app, "PUT", &format!("{g}/items/{ia}/edits"), &owner, Some(json!({"rotate": 90, "exposure": 0.5}))).await;
        wait_until_processed(&app, &owner).await;
        let thumb = request(&app, "GET", &format!("/media/gallery/items/{ia}/thumb"), &owner, None, None).await;
        let img = image::load_from_memory(&to_bytes(thumb.into_body(), 1 << 20).await.unwrap()).unwrap();
        assert_eq!((img.width(), img.height()), (64, 32), "upright 32x64, turned once more");
        assert_eq!(fs::read(photos.join("A.jpg")).unwrap(), before);
        let exported = json_ok(&app, "POST", &format!("{g}/items/{ia}/export"), &owner, None).await;
        assert_eq!(exported["path"], "/Photos/A (edited).jpg");
        let copy = image::open(photos.join("A (edited).jpg")).unwrap();
        assert_eq!((copy.width(), copy.height()), (64, 32), "same as the edited preview; its EXIF says upright");
        let tags = crate::media::meta::read_visual(&photos.join("A (edited).jpg")).unwrap();
        assert_eq!((tags.orientation, tags.make.as_deref()), (1, Some("Feather")));
        assert_eq!(request(&app, "PUT", &format!("{g}/items/{ia}/edits"), &owner, Some(json!({"exposure": 9})), None).await.status(), StatusCode::BAD_REQUEST);

        // Uploads land in the library with their own date, duplicates are flagged.
        let check = json_ok(&app, "POST", &format!("{g}/upload/check"), &owner, Some(json!({"files": [{"name": "B.jpg", "size": fs::metadata(photos.join("B.jpg")).unwrap().len()}, {"name": "New.jpg", "size": 10}]}))).await;
        assert_eq!(check, json!([ib, null]));
        let body = jpeg_with_exif(20, 20);
        let up = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1{g}/libraries/1/upload?folder=Imports&name=Up.jpg&offset=0&total={}&lastModified=1600000000000", body.len()))
                    .header(header::COOKIE, &owner)
                    .body(Body::from(body.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(up.status(), StatusCode::OK);
        let uploaded = photos.join("Imports/Up.jpg");
        assert_eq!(fs::read(&uploaded).unwrap(), body);
        assert_eq!(fs::metadata(&uploaded).unwrap().modified().unwrap().duration_since(UNIX_EPOCH).unwrap().as_secs(), 1_600_000_000);
        assert_eq!(request(&app, "GET", &format!("{g}/libraries/1/upload?name=Up.jpg"), &friend, None, None).await.status(), StatusCode::NOT_FOUND);

        // Public link with a password and location removal.
        let link = json_ok(&app, "POST", &format!("{g}/shares"), &owner, Some(json!({"title": "Sunsets", "itemIds": [ia, ib], "password": "letmein!", "stripLocation": true}))).await;
        let token = link["token"].as_str().unwrap().to_owned();
        assert_eq!(request(&app, "GET", &format!("/public/gallery/{token}"), "", None, None).await.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(request(&app, "POST", &format!("/public/gallery/{token}/unlock"), "", Some(json!({"password": "nope"})), None).await.status(), StatusCode::UNAUTHORIZED);
        let key = json_ok(&app, "POST", &format!("/public/gallery/{token}/unlock"), "", Some(json!({"password": "letmein!"}))).await["key"].as_str().unwrap().to_owned();
        let public = json_ok(&app, "GET", &format!("/public/gallery/{token}?key={key}"), "", None).await;
        assert_eq!(public["items"].as_array().unwrap().len(), 2);
        assert!(public["items"][0]["place"].is_null());
        let file = request(&app, "GET", &format!("/public/gallery/{token}/items/{ia}/file?key={key}"), "", None, None).await;
        assert_eq!(file.status(), StatusCode::OK);
        let stripped = to_bytes(file.into_body(), 1 << 20).await.unwrap();
        assert!(!stripped.windows(4).any(|w| w == b"Exif"), "location data removed");
        assert!(image::load_from_memory(&stripped).is_ok());
        assert_eq!(request(&app, "GET", &format!("/public/gallery/{token}/items/{icopy}/thumb?key={key}"), "", None, None).await.status(), StatusCode::NOT_FOUND);
        let listed = json_ok(&app, "GET", &format!("{g}/shares"), &owner, None).await;
        let share_id = listed[0]["id"].as_i64().unwrap();
        assert_eq!(listed[0]["views"], 1);
        json_ok(&app, "DELETE", &format!("{g}/shares/{share_id}"), &owner, None).await;
        assert_eq!(request(&app, "GET", &format!("/public/gallery/{token}?key={key}"), "", None, None).await.status(), StatusCode::NOT_FOUND);

        drop(app);
        drop(state);
        pool.close().await;
        drop(pool);
        db::remove_test_dir(&dir).await;
    }

    #[allow(clippy::too_many_arguments)]
    fn tagged_wav(path: &std::path::Path, title: &str, artist: &str, album: &str, track: u32, genre: &str, year: u32, cover: bool) {
        use lofty::{config::WriteOptions, picture::{MimeType, Picture, PictureType}, tag::{Accessor, ItemKey, Tag, TagExt, TagType}};
        // One second of silence at 8 kHz.
        let samples = 8000u32;
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + samples * 2).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data");
        wav.extend((samples * 2).to_le_bytes());
        wav.extend(vec![0u8; (samples * 2) as usize]);
        fs::write(path, wav).unwrap();
        let mut tag = Tag::new(TagType::Id3v2);
        tag.set_title(title.into());
        tag.set_artist(artist.into());
        tag.set_album(album.into());
        tag.insert_text(ItemKey::AlbumArtist, artist.into());
        tag.set_track(track);
        tag.set_genre(genre.into());
        tag.set_year(year);
        if cover {
            let mut png = Vec::new();
            image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(64, 64, image::Rgb([200, 40, 40]))).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
            tag.push_picture(Picture::new_unchecked(PictureType::CoverFront, Some(MimeType::Png), None, png));
        }
        tag.save_to_path(path, WriteOptions::default()).unwrap();
    }

    #[tokio::test]
    async fn music_library_playlists_and_subsonic() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("feather-music-{}-{nonce}", std::process::id()));
        let storage = dir.join("data");
        let music = storage.join("Music");
        fs::create_dir_all(music.join("Ana Moura/Night Songs")).unwrap();
        fs::create_dir_all(music.join("Blue Trio/Late")).unwrap();
        tagged_wav(&music.join("Ana Moura/Night Songs/02 Second.wav"), "Second", "Ana Moura", "Night Songs", 2, "Fado", 2021, true);
        tagged_wav(&music.join("Ana Moura/Night Songs/01 First.wav"), "First", "Ana Moura", "Night Songs", 1, "Fado", 2021, true);
        tagged_wav(&music.join("Blue Trio/Late/01 Midnight.wav"), "Midnight", "Blue Trio", "Late", 1, "Jazz", 1999, false);
        fs::write(music.join("Ana Moura/Night Songs/01 First.lrc"), "[00:00.50]Hello\n[00:01.00]World\n").unwrap();

        let cfg = crate::config::Config { data_dir: dir.clone(), files_root: storage.clone(), ..Default::default() };
        let pool = db::connect(&cfg).await.unwrap();
        let hash = crate::auth::hash_password("Feather-media-local-fixture!".into()).await.unwrap();
        sqlx::query("INSERT INTO users (username,password_hash,role,created_at) VALUES ('owner',?,'admin',1)").bind(&hash).execute(&pool).await.unwrap();
        let state = AppState::new(cfg, pool.clone(), crate::auth::load_or_create_keys(&dir).unwrap(), crate::api::telemetry::spawn_sampler(Duration::from_secs(1)), None, reqwest::Client::new());
        state.media.set_workers(1);
        crate::media::worker::spawn(state.clone());
        let app = Router::new()
            .nest("/api/v1", crate::api::router())
            .nest("/rest", crate::api::subsonic::router())
            .layer(Extension(ConnectInfo("127.0.0.1:41203".parse::<SocketAddr>().unwrap())))
            .with_state(state.clone());
        let owner = login(&app, "owner").await;
        scan_folder(&app, "music", "/Music", &owner, false).await;
        wait_until_processed(&app, &owner).await;
        let m = "/media/music";

        let artists = json_ok(&app, "GET", &format!("{m}/artists"), &owner, None).await;
        assert_eq!(artists.as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Ana Moura", "Blue Trio"]);
        let ana = artists[0]["id"].as_i64().unwrap();
        assert_eq!(artists[0]["albumCount"], 1);
        assert_eq!(artists[0]["trackCount"], 2);
        let albums = json_ok(&app, "GET", &format!("{m}/albums?sort=year"), &owner, None).await;
        assert_eq!(albums[0]["name"], "Night Songs");
        assert_eq!(albums[0]["year"], 2021);
        assert!(albums[0]["coverThumb"].as_i64().is_some(), "{albums}");
        let album_id = albums[0]["id"].as_i64().unwrap();
        let detail = json_ok(&app, "GET", &format!("{m}/albums/{album_id}"), &owner, None).await;
        let titles: Vec<&str> = detail["tracks"].as_array().unwrap().iter().map(|t| t["title"].as_str().unwrap()).collect();
        assert_eq!(titles, ["First", "Second"], "track order follows track numbers");
        let first = detail["tracks"][0]["id"].as_i64().unwrap();
        let second = detail["tracks"][1]["id"].as_i64().unwrap();
        let genres = json_ok(&app, "GET", &format!("{m}/genres"), &owner, None).await;
        assert_eq!(genres[0]["name"], "Fado");
        let found = json_ok(&app, "GET", &format!("{m}/search?q=midnight"), &owner, None).await;
        assert_eq!(found["tracks"][0]["title"], "Midnight");
        let artist = json_ok(&app, "GET", &format!("{m}/artists/{ana}"), &owner, None).await;
        assert_eq!(artist["albums"][0]["name"], "Night Songs");

        // Plays, ratings, lyrics and stats.
        json_ok(&app, "POST", &format!("{m}/plays"), &owner, Some(json!({"itemId": first, "seconds": 1.0}))).await;
        json_ok(&app, "POST", &format!("{m}/plays"), &owner, Some(json!({"itemId": first, "seconds": 1.0}))).await;
        let tracks = json_ok(&app, "GET", &format!("{m}/tracks?sort=played&limit=1"), &owner, None).await;
        assert_eq!((tracks[0]["id"].as_i64(), tracks[0]["plays"].as_i64()), (Some(first), Some(1)), "repeats within a minute count once");
        json_ok(&app, "PUT", &format!("{m}/tracks/{second}/rating"), &owner, Some(json!({"rating": 4}))).await;
        let lyrics = json_ok(&app, "GET", &format!("{m}/tracks/{first}/lyrics"), &owner, None).await;
        assert_eq!(lyrics["synced"][1], json!({"time": 1.0, "text": "World"}));
        let stats = json_ok(&app, "GET", &format!("{m}/stats?days=7"), &owner, None).await;
        assert_eq!(stats["plays"], 1);
        assert_eq!(stats["topArtists"][0]["name"], "Ana Moura");
        let home = json_ok(&app, "GET", &format!("{m}/home"), &owner, None).await;
        assert_eq!(home["counts"], json!({"tracks": 3, "albums": 2, "artists": 2}));
        assert_eq!(home["mostPlayed"][0]["id"], first);

        // Playlists: normal, appended, exported and re-imported; smart by rules.
        let pl = json_ok(&app, "POST", &format!("{m}/playlists"), &owner, Some(json!({"name": "Evening", "itemIds": [second]}))).await["id"].as_i64().unwrap();
        json_ok(&app, "POST", &format!("{m}/playlists/{pl}/items"), &owner, Some(json!({"ids": [first]}))).await;
        let p = json_ok(&app, "GET", &format!("{m}/playlists/{pl}"), &owner, None).await;
        assert_eq!(p["tracks"].as_array().unwrap().iter().map(|t| t["id"].as_i64().unwrap()).collect::<Vec<_>>(), [second, first]);
        let m3u = request(&app, "GET", &format!("{m}/playlists/{pl}/m3u"), &owner, None, None).await;
        let m3u = String::from_utf8(to_bytes(m3u.into_body(), 1 << 16).await.unwrap().to_vec()).unwrap();
        assert!(m3u.starts_with("#EXTM3U") && m3u.contains("#EXTINF:1,Ana Moura - Second") && m3u.contains("/Music/Ana Moura/Night Songs/01 First.wav"), "{m3u}");
        let imported = json_ok(&app, "POST", &format!("{m}/playlists/import"), &owner, Some(json!({"name": "Copy", "content": m3u}))).await;
        assert_eq!(imported["matched"], 2);
        let smart = json_ok(&app, "POST", &format!("{m}/playlists"), &owner, Some(json!({"name": "Fado rated", "rules": {"match": "all", "rules": [{"field": "genre", "value": "Fado"}, {"field": "rating", "value": 3}]}}))).await["id"].as_i64().unwrap();
        let sp = json_ok(&app, "GET", &format!("{m}/playlists/{smart}"), &owner, None).await;
        assert_eq!(sp["tracks"].as_array().unwrap().len(), 1);
        assert_eq!(sp["tracks"][0]["id"], second);
        json_ok(&app, "POST", &format!("{m}/stations"), &owner, Some(json!({"name": "Jazz FM", "streamUrl": "https://example.org/jazz.mp3"}))).await;
        assert_eq!(request(&app, "POST", &format!("{m}/stations"), &owner, Some(json!({"name": "Bad", "streamUrl": "file:///etc/passwd"})), None).await.status(), StatusCode::BAD_REQUEST);

        // Subsonic with an app password.
        let app_pw = json_ok(&app, "POST", &format!("{m}/app-passwords"), &owner, Some(json!({"name": "Symfonium"}))).await;
        let secret = app_pw["password"].as_str().unwrap().to_owned();
        let stored: String = sqlx::query_scalar("SELECT secret FROM music_app_passwords").fetch_one(&pool).await.unwrap();
        assert_ne!(stored, secret, "app passwords are stored encrypted");
        let rest = |q: String| {
            let app = app.clone();
            async move {
                let r = app.oneshot(Request::builder().uri(format!("/rest/{q}")).body(Body::empty()).unwrap()).await.unwrap();
                let ct = r.headers().get(header::CONTENT_TYPE).map(|v| v.to_str().unwrap().to_owned()).unwrap_or_default();
                (ct, to_bytes(r.into_body(), 1 << 20).await.unwrap())
            }
        };
        let auth = format!("u=owner&p={secret}&v=1.16.1&c=test&f=json");
        let salt = "c19b2d";
        let token = hex::encode(<md5::Md5 as md5::Digest>::digest(format!("{secret}{salt}").as_bytes()));
        let (_, body) = rest(format!("ping.view?u=owner&t={token}&s={salt}&v=1.16.1&c=test&f=json")).await;
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["subsonic-response"]["status"], "ok");
        let (_, body) = rest("ping.view?u=owner&p=Feather-media-local-fixture!&f=json".into()).await;
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["subsonic-response"]["error"]["code"], 40, "the account password is not accepted");
        let (ct, body) = rest(format!("getArtists?u=owner&p=enc:{}", hex::encode(&secret))).await;
        let xml = String::from_utf8(body.to_vec()).unwrap();
        assert!(ct.starts_with("application/xml") && xml.contains("<artist ") && xml.contains(" id=\"ar-") && xml.contains("name=\"Ana Moura\""), "{xml}");
        let (_, body) = rest(format!("getAlbum?id=al-{album_id}&{auth}")).await;
        let album = serde_json::from_slice::<Value>(&body).unwrap();
        assert_eq!(album["subsonic-response"]["album"]["song"][0]["title"], "First");
        assert_eq!(album["subsonic-response"]["album"]["song"][0]["suffix"], "wav");
        let r = app.clone().oneshot(Request::builder().uri(format!("/rest/stream?id={first}&{auth}")).header(header::RANGE, "bytes=0-3").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(r.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(to_bytes(r.into_body(), 16).await.unwrap().as_ref(), b"RIFF");
        let (ct, _) = rest(format!("getCoverArt?id=al-{album_id}&size=300&{auth}")).await;
        assert_eq!(ct, "image/jpeg");
        rest(format!("star?id={second}&{auth}")).await;
        let (_, body) = rest(format!("getStarred2?{auth}")).await;
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["subsonic-response"]["starred2"]["song"][0]["id"], second.to_string());
        rest(format!("scrobble?id={second}&submission=true&{auth}")).await;
        let plays: i64 = sqlx::query_scalar("SELECT count(*) FROM music_plays WHERE item_id = ?").bind(second).fetch_one(&pool).await.unwrap();
        assert_eq!(plays, 1);
        let (_, body) = rest(format!("getLyricsBySongId?id={first}&{auth}")).await;
        let l = serde_json::from_slice::<Value>(&body).unwrap();
        assert_eq!(l["subsonic-response"]["lyricsList"]["structuredLyrics"][0]["line"][0], json!({"start": 500, "value": "Hello"}));
        let (_, body) = rest(format!("createPlaylist?name=From%20app&songId={first}&songId={second}&{auth}")).await;
        let created = serde_json::from_slice::<Value>(&body).unwrap();
        assert_eq!(created["subsonic-response"]["playlist"]["songCount"], 2);
        let (_, body) = rest(format!("search3?query=night&{auth}")).await;
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["subsonic-response"]["searchResult3"]["album"][0]["name"], "Night Songs");
        let (_, body) = rest(format!("getInternetRadioStations?{auth}")).await;
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["subsonic-response"]["internetRadioStations"]["internetRadioStation"][0]["name"], "Jazz FM");

        // Signed media links: read-only, media addresses only, tamper-proof.
        let mt = json_ok(&app, "POST", "/media/token", &owner, None).await["token"].as_str().unwrap().to_owned();
        let ok = request(&app, "GET", &format!("/media/music/items/{first}/file?mt={mt}"), "", None, Some("bytes=0-3")).await;
        assert_eq!(ok.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(request(&app, "GET", &format!("/auth/me?mt={mt}"), "", None, None).await.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(request(&app, "PUT", &format!("/media/music/tracks/{first}/rating?mt={mt}"), "", Some(json!({"rating": 1})), None).await.status(), StatusCode::UNAUTHORIZED);
        let forged = mt.replacen("fmt_1.", "fmt_2.", 1);
        assert_eq!(request(&app, "GET", &format!("/media/music/items/{first}/file?mt={forged}"), "", None, None).await.status(), StatusCode::UNAUTHORIZED);

        drop(app);
        drop(state);
        pool.close().await;
        drop(pool);
        db::remove_test_dir(&dir).await;
    }

    #[tokio::test]
    async fn movies_shows_details_limits_and_rooms() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("feather-movies-{}-{nonce}", std::process::id()));
        let storage = dir.join("data");
        let lib = storage.join("Movies");
        fs::create_dir_all(lib.join("Dark Waters (2021)/Season 1")).unwrap();
        fs::create_dir_all(lib.join("Arrival (2016)")).unwrap();
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(200, 300, image::Rgb([20, 40, 90]))).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        fs::write(lib.join("Dark Waters (2021)/tvshow.nfo"), "<tvshow><title>Dark Waters</title><genre>Drama</genre><mpaa>TV-14</mpaa><plot>A town by the sea.</plot></tvshow>").unwrap();
        fs::write(lib.join("Dark Waters (2021)/poster.png"), &png).unwrap();
        fs::write(lib.join("Dark Waters (2021)/Season 1/Dark.Waters.S01E01.Pilot.mp4"), b"\0\0\0\x18ftypmp42").unwrap();
        fs::write(lib.join("Dark Waters (2021)/Season 1/Dark.Waters.S01E02.The.Lighthouse.mp4"), b"\0\0\0\x18ftypmp42").unwrap();
        fs::write(lib.join("Arrival (2016)/Arrival.2016.1080p.mp4"), b"\0\0\0\x18ftypmp42").unwrap();
        fs::write(lib.join("Arrival (2016)/poster.png"), &png).unwrap();
        fs::write(lib.join("Arrival (2016)/fanart.png"), &png).unwrap();
        fs::write(lib.join("Arrival (2016)/Arrival.2016.1080p.en.srt"), "1\n00:00:01,000 --> 00:00:02,500\nHello\n").unwrap();
        fs::write(lib.join("Arrival (2016)/movie.nfo"), "<movie><title>Arrival</title><year>2016</year><genre>Sci-Fi</genre><mpaa>PG-13</mpaa><set><name>Villeneuve</name></set><actor><name>Amy Adams</name></actor></movie>").unwrap();

        let cfg = crate::config::Config { data_dir: dir.clone(), files_root: storage.clone(), ..Default::default() };
        let pool = db::connect(&cfg).await.unwrap();
        let hash = crate::auth::hash_password("Feather-media-local-fixture!".into()).await.unwrap();
        for (u, r) in [("owner", "admin"), ("kid", "member")] {
            sqlx::query("INSERT INTO users (username,password_hash,role,created_at) VALUES (?,?,?,1)").bind(u).bind(&hash).bind(r).execute(&pool).await.unwrap();
        }
        let state = AppState::new(cfg, pool.clone(), crate::auth::load_or_create_keys(&dir).unwrap(), crate::api::telemetry::spawn_sampler(Duration::from_secs(1)), None, reqwest::Client::new());
        state.media.set_workers(1);
        crate::media::worker::spawn(state.clone());
        let app = Router::new()
            .nest("/api/v1", crate::api::router())
            .layer(Extension(ConnectInfo("127.0.0.1:41204".parse::<SocketAddr>().unwrap())))
            .with_state(state.clone());
        let owner = login(&app, "owner").await;
        let kid = login(&app, "kid").await;
        scan_folder(&app, "movies", "/Movies", &owner, true).await;
        wait_until_processed(&app, &owner).await;
        let v = "/media/movies";

        let home = json_ok(&app, "GET", &format!("{v}/home"), &owner, None).await;
        assert_eq!(home["counts"], json!({"movies": 1, "shows": 1}));
        assert_eq!(home["hero"][0]["title"], "Arrival");
        let movies = json_ok(&app, "GET", &format!("{v}/browse?q=amy"), &owner, None).await;
        assert_eq!(movies[0]["title"], "Arrival");
        assert_eq!(movies[0]["year"], 2016);
        let movie = movies[0]["id"].as_i64().unwrap();
        assert!(movies[0]["thumb"].as_i64().is_some(), "poster thumbnail made from poster.png");

        let shows = json_ok(&app, "GET", &format!("{v}/shows"), &owner, None).await;
        assert_eq!((shows[0]["title"].as_str(), shows[0]["episodes"].as_i64()), (Some("Dark Waters"), Some(2)));
        let show_id = shows[0]["id"].as_i64().unwrap();
        let show = json_ok(&app, "GET", &format!("{v}/shows/{show_id}"), &owner, None).await;
        let eps = show["seasons"][0]["episodes"].as_array().unwrap();
        assert_eq!(eps.iter().map(|e| e["title"].as_str().unwrap()).collect::<Vec<_>>(), ["Pilot", "The Lighthouse"]);
        let (e1, e2) = (eps[0]["id"].as_i64().unwrap(), eps[1]["id"].as_i64().unwrap());
        assert_eq!(show["nextUp"]["id"], e1);
        json_ok(&app, "PUT", &format!("{v}/details/{e1}/watched"), &owner, Some(json!({"watched": true}))).await;
        let home = json_ok(&app, "GET", &format!("{v}/home"), &owner, None).await;
        assert_eq!(home["nextUp"][0]["id"], e2, "{home}");
        assert_eq!(request(&app, "GET", &format!("{v}/shows/{show_id}/art/poster"), &owner, None, None).await.status(), StatusCode::OK);

        let d = json_ok(&app, "GET", &format!("{v}/details/{movie}"), &owner, None).await;
        assert_eq!(d["cast"], json!(["Amy Adams"]));
        assert_eq!(d["hasBackdrop"], true);
        assert_eq!(d["subtitles"][0]["key"], "x0");
        assert_eq!(d["subtitles"][0]["label"], "en");
        let sub = request(&app, "GET", &format!("{v}/details/{movie}/subtitles/x0.vtt"), &owner, None, None).await;
        assert_eq!(sub.headers()[header::CONTENT_TYPE], "text/vtt; charset=utf-8");
        let text = String::from_utf8(to_bytes(sub.into_body(), 4096).await.unwrap().to_vec()).unwrap();
        assert!(text.starts_with("WEBVTT") && text.contains("00:00:01.000 --> 00:00:02.500"), "{text}");
        assert_eq!(request(&app, "GET", &format!("{v}/details/{movie}/art/backdrop"), &owner, None, None).await.status(), StatusCode::OK);
        let cols = json_ok(&app, "GET", &format!("{v}/collections"), &owner, None).await;
        assert_eq!(cols[0]["name"], "Villeneuve");

        // An age limit hides the PG-13 movie and the TV-14 show from the kid everywhere.
        assert_eq!(json_ok(&app, "GET", &format!("{v}/browse"), &kid, None).await.as_array().unwrap().len(), 1);
        json_ok(&app, "PUT", &format!("{v}/limits"), &owner, Some(json!({"userId": 2, "maxAge": 12}))).await;
        assert!(json_ok(&app, "GET", &format!("{v}/browse"), &kid, None).await.as_array().unwrap().is_empty());
        assert!(json_ok(&app, "GET", &format!("{v}/shows"), &kid, None).await.as_array().unwrap().is_empty());
        assert_eq!(request(&app, "GET", &format!("{v}/details/{movie}"), &kid, None, None).await.status(), StatusCode::NOT_FOUND);
        assert_eq!(request(&app, "GET", &format!("/media/movies/items/{movie}/file"), &kid, None, None).await.status(), StatusCode::NOT_FOUND);
        assert_eq!(request(&app, "PUT", &format!("{v}/limits"), &kid, Some(json!({"userId": 1, "maxAge": 0})), None).await.status(), StatusCode::FORBIDDEN);

        // Progress and watch-together rooms.
        let p = json_ok(&app, "PUT", &format!("{v}/details/{movie}/progress"), &owner, Some(json!({"position": 42.0}))).await;
        assert_eq!(p["completed"], false);
        let room = json_ok(&app, "POST", &format!("{v}/together"), &owner, Some(json!({"itemId": movie}))).await;
        assert_eq!(room["room"].as_str().unwrap().len(), 6);
        assert_eq!(request(&app, "POST", &format!("{v}/together"), &kid, Some(json!({"itemId": movie})), None).await.status(), StatusCode::NOT_FOUND);
        // No length yet (no FFmpeg here): streaming explains why instead of failing later.
        assert_eq!(request(&app, "POST", &format!("{v}/details/{movie}/hls"), &owner, Some(json!({})), None).await.status(), StatusCode::BAD_REQUEST);

        drop(app);
        drop(state);
        pool.close().await;
        drop(pool);
        db::remove_test_dir(&dir).await;
    }
}
