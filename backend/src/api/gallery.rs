//! Feather Gallery: browsing with filters, timeline buckets, map points,
//! explore, memories, albums (manual and rule-based), tags, ratings,
//! corrections, bulk actions, recycle bin, edits and export, motion photos,
//! duplicates and uploads. Public share links live in `gallery_share`.
//!
//! Who may do what:
//! - see an item: its library is yours or shared, or it is in an album you own or belong to;
//! - change an item (rating, caption, tags, date, location, edits, bin): its library is
//!   yours, or you are an administrator and the library is shared.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Mutex,
    time::Duration,
};

use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::Response,
    routing::{get, post, put},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{FromRow, QueryBuilder, Sqlite};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use super::{file_extras, files};
use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    media::{edit, indexer, thumbs},
    state::AppState,
};

pub const MAX_BULK: usize = 1000;
const RAW_EXT: &[&str] = &["dng", "cr2", "cr3", "nef", "arw", "orf", "rw2", "raf"];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/browse", get(browse))
        .route("/timeline", get(timeline))
        .route("/map", get(map_points))
        .route("/explore", get(explore))
        .route("/memories", get(memories))
        .route("/duplicates", get(duplicates))
        .route("/duplicates/ignore", post(ignore_duplicates))
        .route("/tags", get(tags))
        .route("/bulk", post(bulk))
        .route("/unlock", post(unlock_hidden))
        .route("/settings", get(get_settings).put(put_settings))
        .route("/items/{id}/extra", get(extra))
        .route("/items/{id}/meta", put(update_meta))
        .route("/items/{id}/edits", put(update_edits))
        .route("/items/{id}/export", post(export))
        .route("/items/{id}/motion", get(motion))
        .route("/albums", get(albums).post(create_album))
        .route("/albums/{id}", get(album).put(update_album).delete(delete_album))
        .route("/albums/{id}/items", post(add_album_items).delete(remove_album_items))
        .route("/albums/{id}/members", put(set_members))
        .route("/users", get(people))
        .route("/upload/check", post(upload_check))
        .route(
            "/libraries/{id}/upload",
            get(upload_status).put(upload_chunk).layer(axum::extract::DefaultBodyLimit::max(files::MAX_CHUNK)),
        )
        .nest("/shares", super::gallery_share::owner_router())
}

// ---------------------------------------------------------------------------
// Access rules
// ---------------------------------------------------------------------------

/// `i` (media_items) and `l` (media_libraries) are visible to the user.
pub(crate) fn push_visible(sql: &mut QueryBuilder<'_, Sqlite>, user: i64) {
    sql.push(" (l.kind = 'gallery' AND (l.owner_id = ")
        .push_bind(user)
        .push(" OR l.shared = 1 OR EXISTS (SELECT 1 FROM media_album_items ai JOIN media_albums a ON a.id = ai.album_id
            LEFT JOIN media_album_members am ON am.album_id = a.id AND am.user_id = ")
        .push_bind(user)
        .push(" WHERE ai.item_id = i.id AND (a.owner_id = ")
        .push_bind(user)
        .push(" OR am.user_id IS NOT NULL)))) ");
}

/// Plain-SQL version of `push_visible` for `sqlx::query`; bind the user id three times.
pub(crate) const VISIBLE: &str = "(l.kind = 'gallery' AND (l.owner_id = ? OR l.shared = 1 OR EXISTS (SELECT 1 FROM media_album_items ai
    JOIN media_albums a ON a.id = ai.album_id LEFT JOIN media_album_members am ON am.album_id = a.id AND am.user_id = ?
    WHERE ai.item_id = i.id AND (a.owner_id = ? OR am.user_id IS NOT NULL))))";

async fn can_see(state: &AppState, user: &AuthUser, id: i64) -> ApiResult<()> {
    let sql = format!("SELECT i.id FROM media_items i JOIN media_libraries l ON l.id = i.library_id WHERE i.id = ? AND {VISIBLE}");
    sqlx::query_scalar::<_, i64>(&sql).bind(id).bind(user.id).bind(user.id).bind(user.id).fetch_optional(&state.db).await?.ok_or(AppError::NotFound)?;
    Ok(())
}

#[derive(FromRow)]
struct Editable {
    library_id: i64,
    root: String,
    relative_path: String,
    owner_id: i64,
    shared: bool,
    trash_id: Option<i64>,
    live_video_id: Option<i64>,
}

/// Loads an item the user may change. Viewers who can see it get 403, others 404.
async fn editable(state: &AppState, user: &AuthUser, id: i64) -> ApiResult<Editable> {
    can_see(state, user, id).await?;
    let row: Editable = sqlx::query_as(
        "SELECT i.library_id, l.path AS root, i.relative_path, l.owner_id, l.shared, i.trash_id, i.live_video_id
         FROM media_items i JOIN media_libraries l ON l.id = i.library_id WHERE i.id = ?",
    )
    .bind(id)
    .fetch_one(&state.db)
    .await?;
    if row.owner_id == user.id || (row.shared && user.role == "admin") {
        Ok(row)
    } else {
        Err(AppError::Forbidden("only the library owner can change this photo".into()))
    }
}

fn can_edit_sql(user: &AuthUser) -> String {
    if user.role == "admin" { format!("(l.owner_id = {} OR l.shared = 1)", user.id) } else { format!("(l.owner_id = {})", user.id) }
}

// ---------------------------------------------------------------------------
// Browsing
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default, Clone)]
pub struct Filters {
    /// `timeline` (default), `favorites`, `archive`, `hidden`, `trash`.
    pub(crate) view: Option<String>,
    pub(crate) library: Option<i64>,
    pub(crate) album: Option<i64>,
    pub(crate) tag: Option<String>,
    pub(crate) place: Option<String>,
    pub(crate) country: Option<String>,
    pub(crate) camera: Option<String>,
    /// `image`, `video`, `raw`, `screenshot`, `panorama`, `motion`, `live`.
    pub(crate) media: Option<String>,
    pub(crate) year: Option<i32>,
    pub(crate) month: Option<u32>,
    /// Inclusive range on capture time (Unix seconds, wall clock).
    pub(crate) from: Option<i64>,
    pub(crate) to: Option<i64>,
    pub(crate) rating: Option<i64>,
    #[serde(default)]
    pub(crate) q: String,
    /// `minLat,minLon,maxLat,maxLon`
    pub(crate) bbox: Option<String>,
    pub(crate) sort: Option<String>,
    #[serde(default)]
    pub(crate) offset: i64,
    pub(crate) limit: Option<i64>,
}

#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct GalleryItem {
    id: i64,
    name: String,
    media_type: String,
    size: i64,
    state: i64,
    thumb: Option<i64>,
    taken_at: Option<i64>,
    date_source: Option<String>,
    added_at: Option<i64>,
    width: Option<i64>,
    height: Option<i64>,
    duration: Option<f64>,
    place: Option<String>,
    rating: Option<i64>,
    favorite: bool,
    archived: bool,
    motion: bool,
    live_video_id: Option<i64>,
    edited: bool,
    trashed_at: Option<i64>,
}

const COLUMNS: &str = "SELECT i.id, i.name, i.media_type, i.size, i.state, NULLIF(i.thumb_version, 0) AS thumb,
    COALESCE(i.taken_at, i.modified) AS taken_at, i.date_source, i.added_at, i.width, i.height, i.duration, i.place, i.rating,
    COALESCE(s.favorite, 0) AS favorite, COALESCE(s.archived, 0) AS archived, (i.motion_offset IS NOT NULL) AS motion,
    i.live_video_id, (i.edits IS NOT NULL) AS edited, i.trashed_at
    FROM media_items i JOIN media_libraries l ON l.id = i.library_id
    LEFT JOIN media_state s ON s.item_id = i.id AND s.user_id = ";

/// Hidden items need the account password again within the last ten minutes.
static UNLOCKED: Mutex<Option<HashMap<i64, i64>>> = Mutex::new(None);

fn hidden_unlocked(user: i64) -> bool {
    UNLOCKED.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(&user)).is_some_and(|until| *until > db::now())
}

fn bbox(raw: &str) -> ApiResult<[f64; 4]> {
    let parts: Vec<f64> = raw.split(',').filter_map(|p| p.trim().parse().ok()).collect();
    match parts.as_slice() {
        [a, b, c, d] if parts.iter().all(|v| v.is_finite()) && a <= c && (-90.0..=90.0).contains(a) && (-90.0..=90.0).contains(c) => Ok([*a, *b, *c, *d]),
        _ => Err(AppError::BadRequest("bbox must be minLat,minLon,maxLat,maxLon".into())),
    }
}

/// Filters for public share links (the owner's view, always with month filters).
pub(crate) async fn push_filters_public(state: &AppState, sql: &mut QueryBuilder<'_, Sqlite>, owner: &AuthUser, f: &Filters) -> ApiResult<()> {
    push_filters(state, sql, owner, f, true).await
}

/// Adds every filter after `WHERE`. Shared by browse, timeline and map.
async fn push_filters(state: &AppState, sql: &mut QueryBuilder<'_, Sqlite>, user: &AuthUser, f: &Filters, with_month: bool) -> ApiResult<()> {
    push_visible(sql, user.id);
    let view = f.view.as_deref().unwrap_or("timeline");
    match view {
        "timeline" | "favorites" if f.album.is_none() => {
            sql.push(" AND i.trash_id IS NULL AND COALESCE(s.archived, 0) = 0 AND COALESCE(s.hidden, 0) = 0");
        }
        // Albums and share links keep archived items; archiving only tidies the timeline.
        "timeline" | "favorites" | "shared" => {
            sql.push(" AND i.trash_id IS NULL AND COALESCE(s.hidden, 0) = 0");
        }
        "archive" => {
            sql.push(" AND i.trash_id IS NULL AND s.archived = 1 AND COALESCE(s.hidden, 0) = 0");
        }
        "hidden" => {
            if !hidden_unlocked(user.id) {
                return Err(AppError::Forbidden("enter your password to see hidden items".into()));
            }
            sql.push(" AND i.trash_id IS NULL AND s.hidden = 1");
        }
        "trash" => {
            sql.push(" AND i.trash_id IS NOT NULL AND ").push(can_edit_sql(user));
        }
        _ => return Err(AppError::BadRequest("unknown view".into())),
    }
    if view == "favorites" {
        sql.push(" AND s.favorite = 1");
    }
    // Live photo clips play inside their photo.
    sql.push(" AND i.live_part = 0");
    // Items shared with you through an album show up only inside that album.
    if f.album.is_none() {
        sql.push(" AND (l.owner_id = ").push_bind(user.id).push(" OR l.shared = 1)");
    }
    if let Some(library) = f.library {
        sql.push(" AND l.id = ").push_bind(library);
    }
    if let Some(album) = f.album {
        push_album(state, sql, user, album).await?;
    }
    if let Some(tag) = f.tag.as_deref().filter(|t| !t.is_empty()) {
        sql.push(" AND i.id IN (SELECT it.item_id FROM media_item_tags it JOIN media_tags t ON t.id = it.tag_id WHERE t.name = ").push_bind(tag.to_owned()).push(")");
    }
    if let Some(place) = f.place.as_deref().filter(|p| !p.is_empty()) {
        sql.push(" AND i.place = ").push_bind(place.to_owned());
    }
    if let Some(country) = f.country.as_deref().filter(|p| !p.is_empty()) {
        sql.push(" AND i.country = ").push_bind(country.to_owned());
    }
    if let Some(camera) = f.camera.as_deref().filter(|p| !p.is_empty()) {
        sql.push(" AND trim(COALESCE(i.camera_make, '') || ' ' || COALESCE(i.camera_model, '')) = ").push_bind(camera.to_owned());
    }
    if let Some(media) = f.media.as_deref() {
        push_media(sql, media)?;
    }
    if let Some(year) = f.year {
        sql.push(" AND CAST(strftime('%Y', COALESCE(i.taken_at, i.modified), 'unixepoch') AS INTEGER) = ").push_bind(year);
    }
    if with_month && let Some(month) = f.month {
        if !(1..=12).contains(&month) {
            return Err(AppError::BadRequest("month must be 1–12".into()));
        }
        sql.push(" AND CAST(strftime('%m', COALESCE(i.taken_at, i.modified), 'unixepoch') AS INTEGER) = ").push_bind(month);
    }
    if let Some(from) = f.from {
        sql.push(" AND COALESCE(i.taken_at, i.modified) >= ").push_bind(from);
    }
    if let Some(to) = f.to {
        sql.push(" AND COALESCE(i.taken_at, i.modified) <= ").push_bind(to);
    }
    if let Some(rating) = f.rating {
        sql.push(" AND COALESCE(i.rating, 0) >= ").push_bind(rating);
    }
    if let Some(raw) = f.bbox.as_deref() {
        let [a, b, c, d] = bbox(raw)?;
        sql.push(" AND i.lat BETWEEN ").push_bind(a).push(" AND ").push_bind(c);
        if b <= d {
            sql.push(" AND i.lon BETWEEN ").push_bind(b).push(" AND ").push_bind(d);
        } else {
            // Crosses the antimeridian.
            sql.push(" AND (i.lon >= ").push_bind(b).push(" OR i.lon <= ").push_bind(d).push(")");
        }
    }
    let q = f.q.trim();
    if q.len() > 256 {
        return Err(AppError::BadRequest("search is too long".into()));
    }
    if !q.is_empty() {
        sql.push(" AND (instr(lower(i.name), lower(").push_bind(q.to_owned()).push(")) > 0 OR instr(lower(COALESCE(i.caption, '')), lower(").push_bind(q.to_owned()).push(")) > 0");
        let words: Vec<String> = crate::media::worker::search_name(q).split_whitespace().take(8).map(|w| format!("\"{w}\"*")).collect();
        if !words.is_empty() {
            sql.push(" OR i.id IN (SELECT rowid FROM media_search WHERE media_search MATCH ").push_bind(words.join(" ")).push(")");
        }
        sql.push(" OR i.id IN (SELECT it.item_id FROM media_item_tags it JOIN media_tags t ON t.id = it.tag_id WHERE t.name LIKE ")
            .push_bind(format!("{}%", q.replace(['%', '_'], "")))
            .push("))");
    }
    Ok(())
}

fn push_media(sql: &mut QueryBuilder<'_, Sqlite>, media: &str) -> ApiResult<()> {
    match media {
        "image" | "video" => {
            sql.push(" AND i.media_type = ").push_bind(media.to_owned());
        }
        "raw" => {
            sql.push(" AND lower(i.name) GLOB '*.[a-z][a-z][a-z]' AND (");
            for (n, ext) in RAW_EXT.iter().enumerate() {
                if n > 0 {
                    sql.push(" OR ");
                }
                sql.push(" lower(i.name) LIKE ").push_bind(format!("%.{ext}"));
            }
            sql.push(")");
        }
        "screenshot" => {
            sql.push(" AND i.media_type = 'image' AND (lower(i.name) LIKE '%screenshot%' OR lower(i.name) LIKE 'screen shot%' OR lower(i.name) LIKE 'screen_%')");
        }
        "panorama" => {
            sql.push(" AND i.media_type = 'image' AND i.width >= 2 * i.height AND i.width >= 2000");
        }
        "motion" => {
            sql.push(" AND (i.motion_offset IS NOT NULL OR i.live_video_id IS NOT NULL)");
        }
        "live" => {
            sql.push(" AND i.live_video_id IS NOT NULL");
        }
        _ => return Err(AppError::BadRequest("unknown media filter".into())),
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    items: Vec<GalleryItem>,
    next_offset: Option<i64>,
}

fn order(sort: Option<&str>) -> ApiResult<&'static str> {
    Ok(match sort.unwrap_or("taken_desc") {
        "taken_desc" => "COALESCE(i.taken_at, i.modified) DESC, i.id DESC",
        "taken_asc" => "COALESCE(i.taken_at, i.modified) ASC, i.id ASC",
        "added_desc" => "COALESCE(i.added_at, i.modified) DESC, i.id DESC",
        "name" => "i.name COLLATE NOCASE, i.id",
        "trashed" => "i.trashed_at DESC, i.id DESC",
        _ => return Err(AppError::BadRequest("unknown sort order".into())),
    })
}

async fn browse(user: AuthUser, State(state): State<AppState>, Query(f): Query<Filters>) -> ApiResult<Json<Page>> {
    user.require_scope("read")?;
    let limit = f.limit.unwrap_or(120);
    if !(1..=1000).contains(&limit) || !(0..=10_000_000).contains(&f.offset) {
        return Err(AppError::BadRequest("invalid page".into()));
    }
    let mut sort = f.sort.clone();
    if sort.is_none() && f.view.as_deref() == Some("trash") {
        sort = Some("trashed".into());
    }
    if sort.is_none()
        && let Some(album) = f.album
    {
        sort = sqlx::query_scalar("SELECT sort FROM media_albums WHERE id = ?").bind(album).fetch_optional(&state.db).await?;
    }
    let order = order(sort.as_deref())?;
    let mut sql = QueryBuilder::<Sqlite>::new(COLUMNS);
    sql.push_bind(user.id).push(" WHERE ");
    push_filters(&state, &mut sql, &user, &f, true).await?;
    sql.push(" ORDER BY ").push(order).push(" LIMIT ").push_bind(limit + 1).push(" OFFSET ").push_bind(f.offset);
    let mut items: Vec<GalleryItem> = sql.build_query_as().fetch_all(&state.db).await?;
    let next_offset = (items.len() as i64 > limit).then_some(f.offset + limit);
    items.truncate(limit as usize);
    Ok(Json(Page { items, next_offset }))
}

#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
struct Bucket {
    year: i64,
    month: i64,
    count: i64,
}

/// Item counts per month, newest first, for the timeline scrubber and for
/// sizing months before their items are loaded.
async fn timeline(user: AuthUser, State(state): State<AppState>, Query(f): Query<Filters>) -> ApiResult<Json<Vec<Bucket>>> {
    user.require_scope("read")?;
    let mut sql = QueryBuilder::<Sqlite>::new(
        "SELECT CAST(strftime('%Y', COALESCE(i.taken_at, i.modified), 'unixepoch') AS INTEGER) AS year,
            CAST(strftime('%m', COALESCE(i.taken_at, i.modified), 'unixepoch') AS INTEGER) AS month, count(*) AS count
         FROM media_items i JOIN media_libraries l ON l.id = i.library_id LEFT JOIN media_state s ON s.item_id = i.id AND s.user_id = ",
    );
    sql.push_bind(user.id).push(" WHERE ");
    push_filters(&state, &mut sql, &user, &f, false).await?;
    sql.push(" GROUP BY year, month ORDER BY year DESC, month DESC");
    Ok(Json(sql.build_query_as().fetch_all(&state.db).await?))
}

#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
struct Point {
    id: i64,
    lat: f64,
    lon: f64,
    thumb: Option<i64>,
    taken_at: Option<i64>,
}

async fn map_points(user: AuthUser, State(state): State<AppState>, Query(f): Query<Filters>) -> ApiResult<Json<Vec<Point>>> {
    user.require_scope("read")?;
    let mut sql = QueryBuilder::<Sqlite>::new(
        "SELECT i.id, i.lat, i.lon, NULLIF(i.thumb_version, 0) AS thumb, COALESCE(i.taken_at, i.modified) AS taken_at
         FROM media_items i JOIN media_libraries l ON l.id = i.library_id LEFT JOIN media_state s ON s.item_id = i.id AND s.user_id = ",
    );
    sql.push_bind(user.id).push(" WHERE i.lat IS NOT NULL AND i.lon IS NOT NULL AND ");
    push_filters(&state, &mut sql, &user, &f, true).await?;
    sql.push(" ORDER BY COALESCE(i.taken_at, i.modified) DESC LIMIT 100000");
    Ok(Json(sql.build_query_as().fetch_all(&state.db).await?))
}

// ---------------------------------------------------------------------------
// Explore and memories
// ---------------------------------------------------------------------------

#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
struct Group {
    label: String,
    count: i64,
    cover_id: i64,
    cover_thumb: Option<i64>,
}

async fn groups(state: &AppState, user: &AuthUser, expr: &str, limit: i64) -> ApiResult<Vec<Group>> {
    let mut sql = QueryBuilder::<Sqlite>::new(format!(
        "SELECT g.label, g.count, g.cover_id, NULLIF(c.thumb_version, 0) AS cover_thumb FROM (
            SELECT {expr} AS label, count(*) AS count, max(i.id) AS cover_id
            FROM media_items i JOIN media_libraries l ON l.id = i.library_id LEFT JOIN media_state s ON s.item_id = i.id AND s.user_id = "
    ));
    sql.push_bind(user.id).push(" WHERE ");
    push_filters(state, &mut sql, user, &Filters::default(), true).await?;
    sql.push(format!(" AND {expr} IS NOT NULL AND {expr} <> '' GROUP BY label ORDER BY count DESC, label LIMIT "))
        .push_bind(limit)
        .push(") g JOIN media_items c ON c.id = g.cover_id ORDER BY g.count DESC, g.label");
    Ok(sql.build_query_as().fetch_all(&state.db).await?)
}

async fn count_media(state: &AppState, user: &AuthUser, media: &str) -> ApiResult<i64> {
    let mut sql = QueryBuilder::<Sqlite>::new("SELECT count(*) FROM media_items i JOIN media_libraries l ON l.id = i.library_id LEFT JOIN media_state s ON s.item_id = i.id AND s.user_id = ");
    sql.push_bind(user.id).push(" WHERE ");
    push_filters(state, &mut sql, user, &Filters { media: Some(media.into()), ..Filters::default() }, true).await?;
    Ok(sql.build_query_scalar().fetch_one(&state.db).await?)
}

async fn explore(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let places = groups(&state, &user, "i.place", 60).await?;
    let countries = groups(&state, &user, "i.country", 60).await?;
    let cameras = groups(&state, &user, "trim(COALESCE(i.camera_make, '') || ' ' || COALESCE(i.camera_model, ''))", 30).await?;
    let mut kinds = serde_json::Map::new();
    for media in ["video", "raw", "screenshot", "panorama", "motion"] {
        kinds.insert(media.into(), json!(count_media(&state, &user, media).await?));
    }
    let tags: Vec<(String, i64)> = sqlx::query_as(
        &format!("SELECT t.name, count(*) FROM media_item_tags it JOIN media_tags t ON t.id = it.tag_id JOIN media_items i ON i.id = it.item_id
         JOIN media_libraries l ON l.id = i.library_id WHERE i.trash_id IS NULL AND {VISIBLE} GROUP BY t.id ORDER BY count(*) DESC LIMIT 60"),
    )
    .bind(user.id)
    .bind(user.id)
    .bind(user.id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!({
        "places": places, "countries": countries, "cameras": cameras, "kinds": kinds,
        "tags": tags.into_iter().map(|(name, count)| json!({"name": name, "count": count})).collect::<Vec<_>>(),
    })))
}

#[derive(FromRow, Clone)]
struct Dated {
    id: i64,
    taken_at: i64,
    country: Option<String>,
    place: Option<String>,
    thumb: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Memory {
    kind: &'static str,
    title: String,
    subtitle: String,
    /// Unix range for opening the memory in the timeline.
    from: i64,
    to: i64,
    items: Vec<MemoryItem>,
    count: usize,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct MemoryItem {
    id: i64,
    thumb: Option<i64>,
}

#[derive(Deserialize)]
struct MemoryQuery {
    /// Today's date as the viewer sees it, `YYYY-MM-DD` (defaults to the server's UTC date).
    today: Option<String>,
}

/// "On this day" from earlier years and trips away from home, all from dates
/// and places only.
async fn memories(user: AuthUser, State(state): State<AppState>, Query(q): Query<MemoryQuery>) -> ApiResult<Json<Vec<Memory>>> {
    user.require_scope("read")?;
    let today = match q.today.as_deref() {
        Some(d) => parse_day(d).ok_or_else(|| AppError::BadRequest("today must be YYYY-MM-DD".into()))?,
        None => time::OffsetDateTime::now_utc().date(),
    };
    let mut sql = QueryBuilder::<Sqlite>::new(
        "SELECT i.id, COALESCE(i.taken_at, i.modified) AS taken_at, i.country, i.place, NULLIF(i.thumb_version, 0) AS thumb
         FROM media_items i JOIN media_libraries l ON l.id = i.library_id LEFT JOIN media_state s ON s.item_id = i.id AND s.user_id = ",
    );
    sql.push_bind(user.id).push(" WHERE ");
    push_filters(&state, &mut sql, &user, &Filters { media: Some("image".into()), ..Filters::default() }, true).await?;
    sql.push(" ORDER BY taken_at");
    let rows: Vec<Dated> = sql.build_query_as().fetch_all(&state.db).await?;
    Ok(Json(build_memories(&rows, today)))
}

fn parse_day(s: &str) -> Option<time::Date> {
    let mut parts = s.splitn(3, '-');
    let y: i32 = parts.next()?.parse().ok()?;
    let m: u8 = parts.next()?.parse().ok()?;
    let d: u8 = parts.next()?.parse().ok()?;
    time::Date::from_calendar_date(y, time::Month::try_from(m).ok()?, d).ok()
}

fn date_of(secs: i64) -> Option<time::Date> {
    time::OffsetDateTime::from_unix_timestamp(secs).ok().map(|t| t.date())
}

fn pick(items: &[&Dated], n: usize) -> Vec<MemoryItem> {
    // Spread the picks over the set instead of taking the first few.
    let step = (items.len() as f64 / n as f64).max(1.0);
    (0..n.min(items.len())).map(|k| items[(k as f64 * step) as usize]).map(|d| MemoryItem { id: d.id, thumb: d.thumb }).collect()
}

fn build_memories(rows: &[Dated], today: time::Date) -> Vec<Memory> {
    let mut out = Vec::new();
    // On this day: same month and day in earlier years, newest year first.
    let mut by_year: std::collections::BTreeMap<i32, Vec<&Dated>> = Default::default();
    for r in rows {
        if let Some(d) = date_of(r.taken_at)
            && d.month() == today.month()
            && d.day() == today.day()
            && d.year() < today.year()
        {
            by_year.entry(d.year()).or_default().push(r);
        }
    }
    for (year, items) in by_year.iter().rev() {
        let ago = today.year() - year;
        let start = time::Date::from_calendar_date(*year, today.month(), today.day()).ok().map(|d| d.midnight().assume_utc().unix_timestamp()).unwrap_or(0);
        out.push(Memory {
            kind: "on_this_day",
            title: if ago == 1 { "1 year ago".into() } else { format!("{ago} years ago") },
            subtitle: format!("{} {}, {year}", today.month(), today.day()),
            from: start,
            to: start + 86_399,
            count: items.len(),
            items: pick(items, 12),
        });
    }
    // Trips: runs of photos away from the home country, at most 3 days apart.
    let mut countries: HashMap<&str, usize> = HashMap::new();
    for r in rows {
        if let Some(c) = r.country.as_deref() {
            *countries.entry(c).or_default() += 1;
        }
    }
    let Some(home) = countries.iter().max_by_key(|(_, n)| **n).map(|(c, _)| *c) else { return out };
    let mut trips: Vec<Vec<&Dated>> = Vec::new();
    for r in rows.iter().filter(|r| r.country.as_deref().is_some_and(|c| c != home)) {
        match trips.last_mut() {
            Some(t) if r.taken_at - t.last().map_or(0, |l| l.taken_at) <= 3 * 86_400 => t.push(r),
            _ => trips.push(vec![r]),
        }
    }
    let mut trip_memories: Vec<Memory> = trips
        .into_iter()
        .filter(|t| t.len() >= 5)
        .filter_map(|t| {
            let first = date_of(t.first()?.taken_at)?;
            let last = date_of(t.last()?.taken_at)?;
            let mut places: HashMap<&str, usize> = HashMap::new();
            for r in &t {
                if let Some(c) = r.country.as_deref() {
                    *places.entry(c).or_default() += 1;
                }
            }
            let country = places.iter().max_by_key(|(_, n)| **n).map(|(c, _)| (*c).to_owned())?;
            let town = t.iter().filter_map(|r| r.place.as_deref()).next().map(|p| p.split(',').next().unwrap_or(p).trim().to_owned());
            let days = (last - first).whole_days() + 1;
            Some(Memory {
                kind: "trip",
                title: format!("Trip to {country}"),
                subtitle: format!("{} {} · {} day{}{}", first.month(), first.year(), days, if days == 1 { "" } else { "s" }, town.map(|t| format!(" · {t}")).unwrap_or_default()),
                from: t.first()?.taken_at,
                to: t.last()?.taken_at,
                count: t.len(),
                items: pick(&t, 12),
            })
        })
        .collect();
    trip_memories.reverse();
    out.extend(trip_memories.into_iter().take(12));
    out
}

// ---------------------------------------------------------------------------
// Item details, corrections and edits
// ---------------------------------------------------------------------------

async fn extra(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    can_see(&state, &user, id).await?;
    #[derive(FromRow)]
    struct Row {
        rating: Option<i64>,
        caption: Option<String>,
        edits: Option<String>,
        motion_offset: Option<i64>,
        live_video_id: Option<i64>,
        manual_date: bool,
        manual_location: bool,
        owner_id: i64,
        shared: bool,
        favorite: bool,
        archived: bool,
    }
    let row: Row = sqlx::query_as(
        "SELECT i.rating, i.caption, i.edits, i.motion_offset, i.live_video_id, i.manual_date = 1 AS manual_date, i.manual_location = 1 AS manual_location,
            l.owner_id, l.shared,
            COALESCE((SELECT favorite FROM media_state WHERE item_id = i.id AND user_id = ?), 0) = 1 AS favorite,
            COALESCE((SELECT archived FROM media_state WHERE item_id = i.id AND user_id = ?), 0) = 1 AS archived
         FROM media_items i JOIN media_libraries l ON l.id = i.library_id WHERE i.id = ?",
    )
    .bind(user.id)
    .bind(user.id)
    .bind(id)
    .fetch_one(&state.db)
    .await?;
    let tags: Vec<String> = sqlx::query_scalar("SELECT t.name FROM media_item_tags it JOIN media_tags t ON t.id = it.tag_id WHERE it.item_id = ? ORDER BY t.name").bind(id).fetch_all(&state.db).await?;
    let albums: Vec<(i64, String)> = sqlx::query_as(
        "SELECT a.id, a.name FROM media_album_items ai JOIN media_albums a ON a.id = ai.album_id
         LEFT JOIN media_album_members am ON am.album_id = a.id AND am.user_id = ?
         WHERE ai.item_id = ? AND (a.owner_id = ? OR am.user_id IS NOT NULL) ORDER BY a.name",
    )
    .bind(user.id)
    .bind(id)
    .bind(user.id)
    .fetch_all(&state.db)
    .await?;
    let can_edit = row.owner_id == user.id || (row.shared && user.role == "admin");
    Ok(Json(json!({
        "rating": row.rating, "caption": row.caption, "edits": row.edits.and_then(|e| serde_json::from_str::<Value>(&e).ok()),
        "motion": row.motion_offset.is_some(), "liveVideoId": row.live_video_id, "manualDate": row.manual_date,
        "manualLocation": row.manual_location, "canEdit": can_edit, "favorite": row.favorite, "archived": row.archived, "tags": tags,
        "albums": albums.into_iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Location {
    lat: f64,
    lon: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MetaChange {
    rating: Option<i64>,
    caption: Option<String>,
    tags: Option<Vec<String>>,
    /// Wall-clock capture time; `null` with `resetDate` goes back to the file's own date.
    taken_at: Option<i64>,
    #[serde(default)]
    reset_date: bool,
    location: Option<Location>,
    #[serde(default)]
    clear_location: bool,
    #[serde(default)]
    reset_location: bool,
}

fn clean_tag(name: &str) -> ApiResult<String> {
    let t = name.trim();
    if t.is_empty() || t.chars().count() > 48 || t.chars().any(char::is_control) {
        return Err(AppError::BadRequest("tags must be 1 to 48 visible characters".into()));
    }
    Ok(t.to_owned())
}

async fn tag_id(tx: &mut sqlx::SqliteConnection, name: &str) -> ApiResult<i64> {
    sqlx::query("INSERT INTO media_tags (name) VALUES (?) ON CONFLICT (name) DO NOTHING").bind(name).execute(&mut *tx).await?;
    Ok(sqlx::query_scalar("SELECT id FROM media_tags WHERE name = ?").bind(name).fetch_one(&mut *tx).await?)
}

async fn update_meta(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Json(c): Json<MetaChange>) -> ApiResult<StatusCode> {
    user.require_scope("files")?;
    editable(&state, &user, id).await?;
    let mut tx = state.db.begin().await?;
    if let Some(rating) = c.rating {
        if !(0..=5).contains(&rating) {
            return Err(AppError::BadRequest("rating must be 0 to 5".into()));
        }
        sqlx::query("UPDATE media_items SET rating = NULLIF(?, 0) WHERE id = ?").bind(rating).bind(id).execute(&mut *tx).await?;
    }
    if let Some(caption) = &c.caption {
        let caption = caption.trim();
        if caption.chars().count() > 2000 {
            return Err(AppError::BadRequest("captions can be at most 2,000 characters".into()));
        }
        sqlx::query("UPDATE media_items SET caption = NULLIF(?, '') WHERE id = ?").bind(caption).bind(id).execute(&mut *tx).await?;
    }
    if let Some(tags) = &c.tags {
        if tags.len() > 50 {
            return Err(AppError::BadRequest("at most 50 tags per photo".into()));
        }
        sqlx::query("DELETE FROM media_item_tags WHERE item_id = ?").bind(id).execute(&mut *tx).await?;
        for name in tags {
            let tag = tag_id(&mut tx, &clean_tag(name)?).await?;
            sqlx::query("INSERT OR IGNORE INTO media_item_tags (item_id, tag_id) VALUES (?, ?)").bind(id).bind(tag).execute(&mut *tx).await?;
        }
    }
    if let Some(taken) = c.taken_at {
        if !(0..=4_102_444_800).contains(&taken) {
            return Err(AppError::BadRequest("that date is out of range".into()));
        }
        sqlx::query("UPDATE media_items SET taken_at = ?, date_source = 'exif', manual_date = 1 WHERE id = ?").bind(taken).bind(id).execute(&mut *tx).await?;
    } else if c.reset_date {
        // The worker reads the file's own date again.
        sqlx::query("UPDATE media_items SET manual_date = 0, state = 0 WHERE id = ?").bind(id).execute(&mut *tx).await?;
    }
    if let Some(loc) = &c.location {
        if !(loc.lat.is_finite() && loc.lon.is_finite() && loc.lat.abs() <= 90.0 && loc.lon.abs() <= 180.0) {
            return Err(AppError::BadRequest("that location is out of range".into()));
        }
        let place = state.media.places().and_then(|g| g.lookup(loc.lat, loc.lon));
        sqlx::query("UPDATE media_items SET lat = ?, lon = ?, place = ?, country = ?, manual_location = 1 WHERE id = ?")
            .bind(loc.lat)
            .bind(loc.lon)
            .bind(place.as_ref().map(|p| p.label.clone()))
            .bind(place.as_ref().map(|p| p.country.clone()))
            .bind(id)
            .execute(&mut *tx)
            .await?;
        refresh_search(&mut tx, id).await?;
    } else if c.clear_location {
        sqlx::query("UPDATE media_items SET lat = NULL, lon = NULL, place = NULL, country = NULL, manual_location = 1 WHERE id = ?").bind(id).execute(&mut *tx).await?;
        refresh_search(&mut tx, id).await?;
    } else if c.reset_location {
        sqlx::query("UPDATE media_items SET manual_location = 0, state = 0 WHERE id = ?").bind(id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    state.media.wake.notify_one();
    Ok(StatusCode::NO_CONTENT)
}

/// Keeps the place column of the search index in step with a manual location.
async fn refresh_search(tx: &mut sqlx::SqliteConnection, id: i64) -> ApiResult<()> {
    sqlx::query("UPDATE media_search SET place = (SELECT place FROM media_items WHERE id = ?) WHERE rowid = ?").bind(id).bind(id).execute(&mut *tx).await?;
    Ok(())
}

async fn update_edits(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Json(recipe): Json<Option<edit::Recipe>>) -> ApiResult<StatusCode> {
    user.require_scope("files")?;
    editable(&state, &user, id).await?;
    let media_type: String = sqlx::query_scalar("SELECT media_type FROM media_items WHERE id = ?").bind(id).fetch_one(&state.db).await?;
    if media_type != "image" {
        return Err(AppError::BadRequest("only photos can be edited".into()));
    }
    let json = match recipe.filter(|r| !r.is_identity()) {
        Some(r) => {
            r.validate().map_err(AppError::BadRequest)?;
            Some(serde_json::to_string(&r).map_err(|e| AppError::Internal(e.into()))?)
        }
        None => None,
    };
    // Re-render the previews with (or without) the edits.
    sqlx::query("UPDATE media_items SET edits = ?, state = 0 WHERE id = ?").bind(json).bind(id).execute(&state.db).await?;
    state.media.wake.notify_one();
    Ok(StatusCode::NO_CONTENT)
}

/// Absolute path of an item, re-checked against the Files root.
async fn real_path(state: &AppState, root: &str, rel: &str) -> ApiResult<PathBuf> {
    let state = state.clone();
    let virtual_path = format!("{}/{rel}", root.trim_end_matches('/'));
    tokio::task::spawn_blocking(move || indexer::resolve_visible(&state, &virtual_path)).await.map_err(|e| AppError::Internal(e.into()))?
}

/// Writes "<name> (edited).jpg" next to the original at full resolution.
async fn export(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    user.require_scope("files")?;
    let item = editable(&state, &user, id).await?;
    let edits: Option<String> = sqlx::query_scalar("SELECT edits FROM media_items WHERE id = ?").bind(id).fetch_one(&state.db).await?;
    let recipe: edit::Recipe = edits.and_then(|e| serde_json::from_str(&e).ok()).ok_or_else(|| AppError::BadRequest("this photo has no edits to export".into()))?;
    let source = real_path(&state, &item.root, &item.relative_path).await?;
    let tools = state.media.tools();
    let root = files::Root::open(&state)?;
    let written = tokio::task::spawn_blocking(move || -> Result<PathBuf, String> {
        let original = std::fs::read(&source).map_err(|e| e.to_string())?;
        let img = match thumbs::decode(image::ImageReader::new(std::io::Cursor::new(&original))) {
            Ok(img) => img,
            Err(native_err) if tools.vips => {
                // HEIC, RAW and friends: let libvips make a full-size JPEG first.
                let tmp = std::env::temp_dir().join(format!("feather-export-{}-{}.jpg", std::process::id(), db::now()));
                let ok = std::process::Command::new("vips").arg("copy").arg(&source).arg(format!("{}[Q=95]", tmp.display())).status().is_ok_and(|s| s.success());
                let decoded = if ok { image::ImageReader::open(&tmp).map_err(|e| e.to_string()).and_then(thumbs::decode) } else { Err(native_err) };
                let _ = std::fs::remove_file(&tmp);
                decoded?
            }
            Err(e) => return Err(e),
        };
        let edited = edit::apply(&img, &recipe).to_rgb8();
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 92).encode_image(&edited).map_err(|e| e.to_string())?;
        // Keep the original's camera data and capture date, now upright.
        if let Some(mut tiff) = edit::jpeg_exif(&original) {
            edit::reset_orientation(&mut tiff);
            jpeg = edit::insert_exif(jpeg, &tiff);
        }
        let dir = source.parent().ok_or("no parent folder")?;
        let stem = source.file_stem().and_then(|s| s.to_str()).unwrap_or("photo");
        let mut target = dir.join(format!("{stem} (edited).jpg"));
        let mut n = 2;
        while target.exists() {
            target = dir.join(format!("{stem} (edited {n}).jpg"));
            n += 1;
        }
        std::fs::write(&target, &jpeg).map_err(|e| e.to_string())?;
        if let Ok(modified) = std::fs::metadata(&source).and_then(|m| m.modified()) {
            let _ = std::fs::File::options().write(true).open(&target).and_then(|f| f.set_modified(modified));
        }
        Ok(target)
    })
    .await
    .map_err(|e| AppError::Internal(e.into()))?
    .map_err(|e| AppError::BadRequest(format!("export failed: {e}")))?;
    let path = root.to_virtual(&written);
    let _ = indexer::scan(&state, item.library_id).await;
    db::audit(&state.db, Some(&user.username), "gallery.export", Some(&path), None).await;
    Ok(Json(json!({ "path": path })))
}

/// The video inside a motion photo, with Range support for seeking.
async fn motion(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, headers: HeaderMap) -> ApiResult<Response> {
    user.require_scope("read")?;
    can_see(&state, &user, id).await?;
    let (root, rel, offset): (String, String, Option<i64>) =
        sqlx::query_as("SELECT l.path, i.relative_path, i.motion_offset FROM media_items i JOIN media_libraries l ON l.id = i.library_id WHERE i.id = ?").bind(id).fetch_one(&state.db).await?;
    let offset = offset.ok_or(AppError::NotFound)? as u64;
    let path = real_path(&state, &root, &rel).await?;
    serve_slice(&path, offset, &headers, "video/mp4").await
}

/// Parses a single `bytes=a-b`, `bytes=a-` or `bytes=-n` range.
fn parse_range(header: &str, total: u64) -> Option<(u64, u64)> {
    let spec = header.strip_prefix("bytes=")?;
    let (a, b) = spec.split_once('-')?;
    if total == 0 || spec.contains(',') {
        return None;
    }
    let (from, to) = if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        (total.saturating_sub(n), total - 1)
    } else {
        let from: u64 = a.parse().ok()?;
        let to = if b.is_empty() { total - 1 } else { b.parse::<u64>().ok()?.min(total - 1) };
        (from, to)
    };
    (from <= to && from < total).then_some((from, to))
}

/// Serves bytes `[start..]` of a file as their own resource, honouring one Range.
pub(crate) async fn serve_slice(path: &std::path::Path, start: u64, headers: &HeaderMap, mime: &'static str) -> ApiResult<Response> {
    let mut file = tokio::fs::File::open(path).await?;
    let total = file.metadata().await?.len().checked_sub(start).ok_or(AppError::NotFound)?;
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let (from, to) = match range.as_deref().map(|v| parse_range(v, total)) {
        Some(Some(r)) => r,
        Some(None) => return Err(AppError::BadRequest("range not satisfiable".into())),
        None => (0, total.saturating_sub(1)),
    };
    file.seek(std::io::SeekFrom::Start(start + from)).await?;
    let len = to - from + 1;
    let stream = tokio_util::io::ReaderStream::new(file.take(len));
    let mut response = Response::new(Body::from_stream(stream));
    let h = response.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    if headers.contains_key(header::RANGE) {
        *response.status_mut() = StatusCode::PARTIAL_CONTENT;
        if let Ok(v) = HeaderValue::from_str(&format!("bytes {from}-{to}/{total}")) {
            response.headers_mut().insert(header::CONTENT_RANGE, v);
        }
    }
    Ok(response)
}

// ---------------------------------------------------------------------------
// Bulk actions and the recycle bin
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Bulk {
    ids: Vec<i64>,
    /// favorite, archive, hide, rating, tagAdd, tagRemove, albumAdd, albumRemove,
    /// trash, restore, purge, location, shiftDate
    action: String,
    #[serde(default)]
    value: Value,
}

async fn set_state_flag(state: &AppState, user: i64, ids: &[i64], column: &str, on: bool) -> ApiResult<u64> {
    let mut done = 0;
    for id in ids {
        let sql = format!(
            "INSERT INTO media_state (user_id, item_id, {column}) VALUES (?, ?, ?)
             ON CONFLICT (user_id, item_id) DO UPDATE SET {column} = excluded.{column}"
        );
        done += sqlx::query(&sql).bind(user).bind(id).bind(on).execute(&state.db).await?.rows_affected();
    }
    Ok(done)
}

async fn bulk(user: AuthUser, State(state): State<AppState>, Json(b): Json<Bulk>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let ids: Vec<i64> = b.ids.iter().copied().collect::<HashSet<_>>().into_iter().collect();
    if ids.is_empty() || ids.len() > MAX_BULK {
        return Err(AppError::BadRequest(format!("choose 1 to {MAX_BULK} items")));
    }
    // Everything below acts only on items the person can see.
    let mut visible = Vec::new();
    for id in &ids {
        if can_see(&state, &user, *id).await.is_ok() {
            visible.push(*id);
        }
    }
    let flag = || b.value.as_bool().ok_or_else(|| AppError::BadRequest("value must be true or false".into()));
    let mut skipped = ids.len() - visible.len();
    let done: u64 = match b.action.as_str() {
        "favorite" => set_state_flag(&state, user.id, &visible, "favorite", flag()?).await?,
        "archive" => set_state_flag(&state, user.id, &visible, "archived", flag()?).await?,
        "hide" => set_state_flag(&state, user.id, &visible, "hidden", flag()?).await?,
        "albumAdd" | "albumRemove" => {
            let album = b.value.as_i64().ok_or_else(|| AppError::BadRequest("value must be an album id".into()))?;
            album_write(&state, &user, album).await?;
            let mut n = 0;
            for id in &visible {
                n += if b.action == "albumAdd" {
                    sqlx::query("INSERT OR IGNORE INTO media_album_items (album_id, item_id, added_by, added_at) VALUES (?, ?, ?, ?)").bind(album).bind(id).bind(user.id).bind(db::now())
                } else {
                    sqlx::query("DELETE FROM media_album_items WHERE album_id = ? AND item_id = ?").bind(album).bind(id)
                }
                .execute(&state.db)
                .await?
                .rows_affected();
            }
            touch_album(&state, album).await?;
            n
        }
        action => {
            user.require_scope("files")?;
            let mut n = 0;
            for id in &visible {
                let Ok(item) = editable(&state, &user, *id).await else {
                    skipped += 1;
                    continue;
                };
                match bulk_edit(&state, &user, *id, &item, action, &b.value).await {
                    Ok(true) => n += 1,
                    Ok(false) => skipped += 1,
                    Err(AppError::BadRequest(m)) => return Err(AppError::BadRequest(m)),
                    Err(err) => {
                        tracing::warn!(item = id, action, error = %err, "gallery bulk action failed for one item");
                        skipped += 1;
                    }
                }
            }
            n
        }
    };
    state.media.wake.notify_one();
    Ok(Json(json!({ "done": done, "skipped": skipped })))
}

async fn bulk_edit(state: &AppState, user: &AuthUser, id: i64, item: &Editable, action: &str, value: &Value) -> ApiResult<bool> {
    match action {
        "rating" => {
            let r = value.as_i64().filter(|r| (0..=5).contains(r)).ok_or_else(|| AppError::BadRequest("rating must be 0 to 5".into()))?;
            sqlx::query("UPDATE media_items SET rating = NULLIF(?, 0) WHERE id = ?").bind(r).bind(id).execute(&state.db).await?;
        }
        "tagAdd" | "tagRemove" => {
            let name = clean_tag(value.as_str().unwrap_or_default())?;
            let mut conn = state.db.acquire().await?;
            let tag = tag_id(&mut conn, &name).await?;
            if action == "tagAdd" {
                sqlx::query("INSERT OR IGNORE INTO media_item_tags (item_id, tag_id) VALUES (?, ?)").bind(id).bind(tag).execute(&mut *conn).await?;
            } else {
                sqlx::query("DELETE FROM media_item_tags WHERE item_id = ? AND tag_id = ?").bind(id).bind(tag).execute(&mut *conn).await?;
            }
        }
        "location" => {
            let lat = value.get("lat").and_then(Value::as_f64);
            let lon = value.get("lon").and_then(Value::as_f64);
            let (Some(lat), Some(lon)) = (lat, lon) else { return Err(AppError::BadRequest("value must be {lat, lon}".into())) };
            if lat.abs() > 90.0 || lon.abs() > 180.0 {
                return Err(AppError::BadRequest("that location is out of range".into()));
            }
            let place = state.media.places().and_then(|g| g.lookup(lat, lon));
            sqlx::query("UPDATE media_items SET lat = ?, lon = ?, place = ?, country = ?, manual_location = 1 WHERE id = ?")
                .bind(lat)
                .bind(lon)
                .bind(place.as_ref().map(|p| p.label.clone()))
                .bind(place.as_ref().map(|p| p.country.clone()))
                .bind(id)
                .execute(&state.db)
                .await?;
            let mut conn = state.db.acquire().await?;
            refresh_search(&mut conn, id).await?;
        }
        "shiftDate" => {
            let secs = value.as_i64().filter(|s| s.abs() <= 100 * 365 * 86_400).ok_or_else(|| AppError::BadRequest("value must be seconds to shift by".into()))?;
            sqlx::query("UPDATE media_items SET taken_at = COALESCE(taken_at, modified) + ?, manual_date = 1 WHERE id = ?").bind(secs).bind(id).execute(&state.db).await?;
        }
        "trash" => {
            if item.trash_id.is_some() {
                return Ok(false);
            }
            trash_item(state, user, id, item).await?;
        }
        "restore" => {
            let Some(bin) = item.trash_id else { return Ok(false) };
            restore_item(state, id, item, bin).await?;
        }
        "purge" => {
            user.require_admin().or_else(|_| if item.owner_id == user.id { Ok(()) } else { Err(AppError::Forbidden("only the owner can delete this".into())) })?;
            let Some(bin) = item.trash_id else { return Err(AppError::BadRequest("only items in the recycle bin can be deleted for good".into())) };
            match file_extras::purge_entry(state, bin).await {
                Ok(()) | Err(AppError::NotFound) => {}
                Err(e) => return Err(e),
            }
            sqlx::query("DELETE FROM media_items WHERE id = ?").bind(id).execute(&state.db).await?;
            db::audit(&state.db, Some(&user.username), "gallery.purge", Some(&item.relative_path), None).await;
        }
        _ => return Err(AppError::BadRequest("unknown action".into())),
    }
    Ok(true)
}

async fn trash_item(state: &AppState, user: &AuthUser, id: i64, item: &Editable) -> ApiResult<()> {
    let root = files::Root::open(state)?;
    let real = real_path(state, &item.root, &item.relative_path).await?;
    let bin = file_extras::trash_path(state, &root, &real, &user.username).await?;
    let now = db::now();
    sqlx::query("UPDATE media_items SET trash_id = ?, trashed_at = ? WHERE id = ?").bind(bin).bind(now).bind(id).execute(&state.db).await?;
    // A live photo's clip goes with it.
    if let Some(clip) = item.live_video_id {
        let clip_path: Option<String> = sqlx::query_scalar("SELECT relative_path FROM media_items WHERE id = ? AND trash_id IS NULL").bind(clip).fetch_optional(&state.db).await?;
        if let Some(rel) = clip_path
            && let Ok(real) = real_path(state, &item.root, &rel).await
            && let Ok(bin) = file_extras::trash_path(state, &root, &real, &user.username).await
        {
            sqlx::query("UPDATE media_items SET trash_id = ?, trashed_at = ? WHERE id = ?").bind(bin).bind(now).bind(clip).execute(&state.db).await?;
        }
    }
    db::audit(&state.db, Some(&user.username), "gallery.trash", Some(&item.relative_path), None).await;
    Ok(())
}

async fn restore_item(state: &AppState, id: i64, item: &Editable, bin: i64) -> ApiResult<()> {
    let restored = file_extras::restore_entry(state, bin).await?;
    // If the old name was taken meanwhile, the file comes back under a new name.
    let prefix = format!("{}/", item.root.trim_end_matches('/'));
    let rel = restored.strip_prefix(&prefix).unwrap_or(&item.relative_path).to_owned();
    let name = rel.rsplit('/').next().unwrap_or(&rel).to_owned();
    sqlx::query("UPDATE media_items SET trash_id = NULL, trashed_at = NULL, relative_path = ?, name = ? WHERE id = ?").bind(&rel).bind(&name).bind(id).execute(&state.db).await?;
    if let Some(clip) = item.live_video_id {
        let clip_bin: Option<i64> = sqlx::query_scalar("SELECT trash_id FROM media_items WHERE id = ?").bind(clip).fetch_optional(&state.db).await?.flatten();
        if let Some(clip_bin) = clip_bin
            && let Ok(restored) = file_extras::restore_entry(state, clip_bin).await
        {
            let rel = restored.strip_prefix(&prefix).unwrap_or_default().to_owned();
            sqlx::query("UPDATE media_items SET trash_id = NULL, trashed_at = NULL, relative_path = ? WHERE id = ?").bind(rel).bind(clip).execute(&state.db).await?;
        }
    }
    Ok(())
}

/// Removes Gallery rows whose bin entry is gone (emptied in Files) or older
/// than the retention period. Runs from the media engine's schedule.
pub async fn sweep_trash(state: &AppState) -> ApiResult<u64> {
    let days = load_settings(state).await.trash_days;
    let mut removed = sqlx::query("DELETE FROM media_items WHERE trash_id IS NOT NULL AND trash_id NOT IN (SELECT id FROM file_trash_items)").execute(&state.db).await?.rows_affected();
    let expired: Vec<(i64, i64)> = sqlx::query_as("SELECT id, trash_id FROM media_items WHERE trash_id IS NOT NULL AND trashed_at < ?")
        .bind(db::now() - i64::from(days) * 86_400)
        .fetch_all(&state.db)
        .await?;
    for (id, bin) in expired {
        if matches!(file_extras::purge_entry(state, bin).await, Ok(()) | Err(AppError::NotFound)) {
            removed += sqlx::query("DELETE FROM media_items WHERE id = ?").bind(id).execute(&state.db).await?.rows_affected();
        }
    }
    Ok(removed)
}

// ---------------------------------------------------------------------------
// Hidden items, tags, people and Gallery settings
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct Unlock {
    password: String,
}

async fn unlock_hidden(user: AuthUser, State(state): State<AppState>, Json(body): Json<Unlock>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?").bind(user.id).fetch_one(&state.db).await?;
    if body.password.len() > 512 || !crate::auth::verify_password(body.password, hash).await.map_err(AppError::Internal)? {
        tokio::time::sleep(Duration::from_millis(600)).await;
        return Err(AppError::Unauthorized);
    }
    let until = db::now() + 600;
    UNLOCKED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(user.id, until);
    Ok(Json(json!({ "until": until })))
}

async fn tags(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Vec<String>>> {
    user.require_scope("read")?;
    Ok(Json(sqlx::query_scalar("SELECT name FROM media_tags ORDER BY name COLLATE NOCASE LIMIT 2000").fetch_all(&state.db).await?))
}

/// Other accounts, for sharing albums.
async fn people(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let rows: Vec<(i64, String, Option<String>)> = sqlx::query_as("SELECT id, username, display_name FROM users WHERE id <> ? ORDER BY username").bind(user.id).fetch_all(&state.db).await?;
    Ok(Json(json!(rows.into_iter().map(|(id, username, display)| json!({"id": id, "username": username, "displayName": display})).collect::<Vec<_>>())))
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct GallerySettings {
    /// Days items stay in the recycle bin before they are deleted (1–365).
    pub trash_days: u32,
    /// Map tiles: `none`, `osm` (tile.openstreetmap.org, an outside request) or
    /// `custom` (a tile URL template, such as a self-hosted tile server).
    pub map_provider: String,
    pub map_url: String,
    pub map_attribution: String,
}

impl Default for GallerySettings {
    fn default() -> Self {
        Self { trash_days: 30, map_provider: "none".into(), map_url: String::new(), map_attribution: String::new() }
    }
}

const GALLERY_SETTINGS: &str = "gallery";

pub async fn load_settings(state: &AppState) -> GallerySettings {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(GALLERY_SETTINGS).fetch_optional(&state.db).await.ok().flatten();
    raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default()
}

async fn get_settings(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<GallerySettings>> {
    user.require_scope("read")?;
    Ok(Json(load_settings(&state).await))
}

async fn put_settings(user: AuthUser, State(state): State<AppState>, Json(s): Json<GallerySettings>) -> ApiResult<Json<GallerySettings>> {
    user.require_admin()?;
    if !(1..=365).contains(&s.trash_days) {
        return Err(AppError::BadRequest("keep items in the recycle bin for 1 to 365 days".into()));
    }
    match s.map_provider.as_str() {
        "none" | "osm" => {}
        "custom" => {
            let ok = (s.map_url.starts_with("https://") || s.map_url.starts_with("http://"))
                && s.map_url.contains("{z}")
                && s.map_url.contains("{x}")
                && s.map_url.contains("{y}")
                && s.map_url.len() <= 500
                && !s.map_url.chars().any(|c| c.is_whitespace() || c == '"' || c == '\'');
            if !ok {
                return Err(AppError::BadRequest("the tile address must be an http(s) URL with {z}, {x} and {y}".into()));
            }
            if s.map_attribution.chars().count() > 200 {
                return Err(AppError::BadRequest("the attribution is too long".into()));
            }
        }
        _ => return Err(AppError::BadRequest("map provider must be none, osm or custom".into())),
    }
    let json = serde_json::to_string(&s).map_err(|e| AppError::Internal(e.into()))?;
    sqlx::query("INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value").bind(GALLERY_SETTINGS).bind(json).execute(&state.db).await?;
    db::audit(&state.db, Some(&user.username), "gallery.settings", None, None).await;
    Ok(Json(s))
}

// ---------------------------------------------------------------------------
// Albums
// ---------------------------------------------------------------------------

#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
struct AlbumRow {
    id: i64,
    name: String,
    description: String,
    owner_id: i64,
    owner_name: String,
    cover_item_id: Option<i64>,
    cover_thumb: Option<i64>,
    smart: bool,
    sort: String,
    created_at: i64,
    updated_at: i64,
    /// `owner`, `contributor` or `viewer`.
    role: String,
    member_count: i64,
}

const ALBUM_COLUMNS: &str = "SELECT a.id, a.name, a.description, a.owner_id, u.username AS owner_name, a.cover_item_id,
    NULLIF(c.thumb_version, 0) AS cover_thumb, a.rules IS NOT NULL AS smart, a.sort, a.created_at, a.updated_at,
    CASE WHEN a.owner_id = ? THEN 'owner' ELSE COALESCE(m.role, 'viewer') END AS role,
    (SELECT count(*) FROM media_album_members WHERE album_id = a.id) AS member_count
    FROM media_albums a JOIN users u ON u.id = a.owner_id LEFT JOIN media_items c ON c.id = a.cover_item_id
    LEFT JOIN media_album_members m ON m.album_id = a.id AND m.user_id = ?";

async fn albums(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Vec<Value>>> {
    user.require_scope("read")?;
    let rows: Vec<AlbumRow> = sqlx::query_as(&format!("{ALBUM_COLUMNS} WHERE a.owner_id = ? OR m.user_id IS NOT NULL ORDER BY a.updated_at DESC"))
        .bind(user.id)
        .bind(user.id)
        .bind(user.id)
        .fetch_all(&state.db)
        .await?;
    let mut out = Vec::new();
    for row in rows {
        let count = album_count(&state, &user, row.id).await.unwrap_or(0);
        let mut v = serde_json::to_value(&row).map_err(|e| AppError::Internal(e.into()))?;
        v["count"] = json!(count);
        // Without a chosen cover, use the newest photo.
        if row.cover_item_id.is_none()
            && let Ok(Json(page)) = browse(user.clone(), State(state.clone()), Query(Filters { album: Some(row.id), limit: Some(1), ..Filters::default() })).await
            && let Some(first) = page.items.first()
        {
            v["coverItemId"] = json!(first.id);
            v["coverThumb"] = json!(first.thumb);
        }
        out.push(v);
    }
    Ok(Json(out))
}

async fn album_count(state: &AppState, user: &AuthUser, album: i64) -> ApiResult<i64> {
    let mut sql = QueryBuilder::<Sqlite>::new("SELECT count(*) FROM media_items i JOIN media_libraries l ON l.id = i.library_id LEFT JOIN media_state s ON s.item_id = i.id AND s.user_id = ");
    sql.push_bind(user.id).push(" WHERE ");
    push_filters(state, &mut sql, user, &Filters { album: Some(album), ..Filters::default() }, true).await?;
    Ok(sql.build_query_scalar().fetch_one(&state.db).await?)
}

async fn album_row(state: &AppState, user: &AuthUser, id: i64) -> ApiResult<AlbumRow> {
    sqlx::query_as(&format!("{ALBUM_COLUMNS} WHERE a.id = ? AND (a.owner_id = ? OR m.user_id IS NOT NULL)"))
        .bind(user.id)
        .bind(user.id)
        .bind(id)
        .bind(user.id)
        .fetch_optional(&state.db)
        .await?
        .ok_or(AppError::NotFound)
}

/// Owner or contributor of a manual album.
async fn album_write(state: &AppState, user: &AuthUser, id: i64) -> ApiResult<AlbumRow> {
    let row = album_row(state, user, id).await?;
    if row.smart {
        return Err(AppError::BadRequest("smart albums fill themselves from their rules".into()));
    }
    if row.role == "viewer" {
        return Err(AppError::Forbidden("you can view this album but not add to it".into()));
    }
    Ok(row)
}

async fn album_owner(state: &AppState, user: &AuthUser, id: i64) -> ApiResult<AlbumRow> {
    let row = album_row(state, user, id).await?;
    if row.role != "owner" {
        return Err(AppError::Forbidden("only the album owner can do that".into()));
    }
    Ok(row)
}

async fn touch_album(state: &AppState, id: i64) -> ApiResult<()> {
    sqlx::query("UPDATE media_albums SET updated_at = ? WHERE id = ?").bind(db::now()).bind(id).execute(&state.db).await?;
    Ok(())
}

/// Restricts a query to one album: its members for a manual album, its rules for a smart one.
async fn push_album(state: &AppState, sql: &mut QueryBuilder<'_, Sqlite>, user: &AuthUser, album: i64) -> ApiResult<()> {
    let row = album_row(state, user, album).await?;
    if !row.smart {
        sql.push(" AND i.id IN (SELECT item_id FROM media_album_items WHERE album_id = ").push_bind(album).push(")");
        return Ok(());
    }
    let rules: Option<String> = sqlx::query_scalar("SELECT rules FROM media_albums WHERE id = ?").bind(album).fetch_one(&state.db).await?;
    let rules: Rules = rules.and_then(|r| serde_json::from_str(&r).ok()).ok_or_else(|| AppError::Internal(anyhow::anyhow!("smart album {album} has unreadable rules")))?;
    // A smart album shows the owner's view of the library.
    sql.push(" AND (");
    for (n, rule) in rules.rules.iter().enumerate() {
        if n > 0 {
            sql.push(if rules.r#match == "any" { " OR " } else { " AND " });
        }
        sql.push("(");
        push_rule(sql, rule)?;
        sql.push(")");
    }
    sql.push(")");
    Ok(())
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    /// `all` or `any`.
    #[serde(rename = "match")]
    pub r#match: String,
    pub rules: Vec<Rule>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    /// camera, place, country, year, month, type, rating, tag, favorite, name, after, before, library
    pub field: String,
    pub value: Value,
}

fn validate_rules(r: &Rules) -> ApiResult<()> {
    if !matches!(r.r#match.as_str(), "all" | "any") || r.rules.is_empty() || r.rules.len() > 12 {
        return Err(AppError::BadRequest("a smart album needs 1 to 12 rules and match all or any".into()));
    }
    let mut probe = QueryBuilder::<Sqlite>::new("");
    for rule in &r.rules {
        push_rule(&mut probe, rule)?;
    }
    Ok(())
}

fn push_rule(sql: &mut QueryBuilder<'_, Sqlite>, rule: &Rule) -> ApiResult<()> {
    let text = || rule.value.as_str().map(str::trim).filter(|s| !s.is_empty() && s.len() <= 120).map(str::to_owned).ok_or_else(|| AppError::BadRequest(format!("rule {} needs a text value", rule.field)));
    let number = || rule.value.as_i64().ok_or_else(|| AppError::BadRequest(format!("rule {} needs a number", rule.field)));
    match rule.field.as_str() {
        "camera" => {
            sql.push("instr(lower(COALESCE(i.camera_make, '') || ' ' || COALESCE(i.camera_model, '')), lower(").push_bind(text()?).push(")) > 0");
        }
        "place" => {
            sql.push("instr(lower(COALESCE(i.place, '')), lower(").push_bind(text()?).push(")) > 0");
        }
        "country" => {
            sql.push("i.country = ").push_bind(text()?);
        }
        "name" => {
            sql.push("instr(lower(i.name), lower(").push_bind(text()?).push(")) > 0");
        }
        "year" => {
            sql.push("CAST(strftime('%Y', COALESCE(i.taken_at, i.modified), 'unixepoch') AS INTEGER) = ").push_bind(number()?);
        }
        "month" => {
            let m = number()?;
            if !(1..=12).contains(&m) {
                return Err(AppError::BadRequest("month must be 1–12".into()));
            }
            sql.push("CAST(strftime('%m', COALESCE(i.taken_at, i.modified), 'unixepoch') AS INTEGER) = ").push_bind(m);
        }
        "after" => {
            sql.push("COALESCE(i.taken_at, i.modified) >= ").push_bind(number()?);
        }
        "before" => {
            sql.push("COALESCE(i.taken_at, i.modified) <= ").push_bind(number()?);
        }
        "rating" => {
            sql.push("COALESCE(i.rating, 0) >= ").push_bind(number()?);
        }
        "tag" => {
            sql.push("i.id IN (SELECT it.item_id FROM media_item_tags it JOIN media_tags t ON t.id = it.tag_id WHERE t.name = ").push_bind(text()?).push(")");
        }
        "favorite" => {
            sql.push(if rule.value.as_bool().unwrap_or(true) { "COALESCE(s.favorite, 0) = 1" } else { "COALESCE(s.favorite, 0) = 0" });
        }
        "library" => {
            sql.push("i.library_id = ").push_bind(number()?);
        }
        "type" => {
            // Reuse the explore filters; they start with " AND", so wrap in a subquery-free form.
            sql.push("1 = 1");
            push_media(sql, &text()?)?;
        }
        other => return Err(AppError::BadRequest(format!("unknown rule field {other}"))),
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AlbumInput {
    name: Option<String>,
    description: Option<String>,
    cover_item_id: Option<i64>,
    rules: Option<Rules>,
    sort: Option<String>,
    #[serde(default)]
    item_ids: Vec<i64>,
}

fn album_name(name: &str) -> ApiResult<String> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 100 || n.chars().any(char::is_control) {
        return Err(AppError::BadRequest("album names need 1 to 100 visible characters".into()));
    }
    Ok(n.to_owned())
}

async fn create_album(user: AuthUser, State(state): State<AppState>, Json(input): Json<AlbumInput>) -> ApiResult<(StatusCode, Json<Value>)> {
    user.require_scope("read")?;
    let name = album_name(input.name.as_deref().unwrap_or_default())?;
    let description = input.description.unwrap_or_default();
    if description.chars().count() > 2000 {
        return Err(AppError::BadRequest("descriptions can be at most 2,000 characters".into()));
    }
    if let Some(rules) = &input.rules {
        validate_rules(rules)?;
    }
    let owned: i64 = sqlx::query_scalar("SELECT count(*) FROM media_albums WHERE owner_id = ?").bind(user.id).fetch_one(&state.db).await?;
    if owned >= 1000 {
        return Err(AppError::Conflict("you have reached the limit of 1,000 albums".into()));
    }
    let now = db::now();
    let rules = input.rules.as_ref().map(|r| serde_json::to_string(r).unwrap_or_default());
    let id: i64 = sqlx::query_scalar("INSERT INTO media_albums (owner_id, name, description, rules, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?) RETURNING id")
        .bind(user.id)
        .bind(&name)
        .bind(description.trim())
        .bind(rules)
        .bind(now)
        .bind(now)
        .fetch_one(&state.db)
        .await?;
    if input.rules.is_none() {
        for item in input.item_ids.iter().take(MAX_BULK) {
            if can_see(&state, &user, *item).await.is_ok() {
                sqlx::query("INSERT OR IGNORE INTO media_album_items (album_id, item_id, added_by, added_at) VALUES (?, ?, ?, ?)").bind(id).bind(item).bind(user.id).bind(now).execute(&state.db).await?;
            }
        }
    }
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

async fn album(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let row = album_row(&state, &user, id).await?;
    let rules: Option<String> = sqlx::query_scalar("SELECT rules FROM media_albums WHERE id = ?").bind(id).fetch_one(&state.db).await?;
    let members: Vec<(i64, String, String)> =
        sqlx::query_as("SELECT m.user_id, u.username, m.role FROM media_album_members m JOIN users u ON u.id = m.user_id WHERE m.album_id = ? ORDER BY u.username").bind(id).fetch_all(&state.db).await?;
    let count = album_count(&state, &user, id).await?;
    let mut v = serde_json::to_value(&row).map_err(|e| AppError::Internal(e.into()))?;
    v["rules"] = rules.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or(Value::Null);
    v["members"] = json!(members.into_iter().map(|(id, username, role)| json!({"userId": id, "username": username, "role": role})).collect::<Vec<_>>());
    v["count"] = json!(count);
    if row.cover_item_id.is_none()
        && let Ok(Json(page)) = browse(user.clone(), State(state.clone()), Query(Filters { album: Some(id), limit: Some(1), ..Filters::default() })).await
        && let Some(first) = page.items.first()
    {
        v["coverItemId"] = json!(first.id);
        v["coverThumb"] = json!(first.thumb);
    }
    Ok(Json(v))
}

async fn update_album(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Json(input): Json<AlbumInput>) -> ApiResult<StatusCode> {
    user.require_scope("read")?;
    let row = album_owner(&state, &user, id).await?;
    if let Some(name) = &input.name {
        sqlx::query("UPDATE media_albums SET name = ? WHERE id = ?").bind(album_name(name)?).bind(id).execute(&state.db).await?;
    }
    if let Some(d) = &input.description {
        if d.chars().count() > 2000 {
            return Err(AppError::BadRequest("descriptions can be at most 2,000 characters".into()));
        }
        sqlx::query("UPDATE media_albums SET description = ? WHERE id = ?").bind(d.trim()).bind(id).execute(&state.db).await?;
    }
    if let Some(cover) = input.cover_item_id {
        can_see(&state, &user, cover).await?;
        sqlx::query("UPDATE media_albums SET cover_item_id = ? WHERE id = ?").bind(cover).bind(id).execute(&state.db).await?;
    }
    if let Some(sort) = &input.sort {
        if !matches!(sort.as_str(), "taken_desc" | "taken_asc" | "added_desc") {
            return Err(AppError::BadRequest("unknown sort order".into()));
        }
        sqlx::query("UPDATE media_albums SET sort = ? WHERE id = ?").bind(sort).bind(id).execute(&state.db).await?;
    }
    if let Some(rules) = &input.rules {
        if !row.smart {
            return Err(AppError::BadRequest("only smart albums have rules".into()));
        }
        validate_rules(rules)?;
        sqlx::query("UPDATE media_albums SET rules = ? WHERE id = ?").bind(serde_json::to_string(rules).unwrap_or_default()).bind(id).execute(&state.db).await?;
    }
    touch_album(&state, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_album(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<StatusCode> {
    user.require_scope("read")?;
    album_owner(&state, &user, id).await?;
    // Photos stay in their libraries; only the album goes.
    sqlx::query("DELETE FROM media_albums WHERE id = ?").bind(id).execute(&state.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Ids {
    ids: Vec<i64>,
}

async fn add_album_items(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<Ids>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    album_write(&state, &user, id).await?;
    if body.ids.len() > MAX_BULK {
        return Err(AppError::BadRequest(format!("add at most {MAX_BULK} items at a time")));
    }
    let mut added = 0;
    for item in &body.ids {
        if can_see(&state, &user, *item).await.is_ok() {
            added += sqlx::query("INSERT OR IGNORE INTO media_album_items (album_id, item_id, added_by, added_at) VALUES (?, ?, ?, ?)")
                .bind(id)
                .bind(item)
                .bind(user.id)
                .bind(db::now())
                .execute(&state.db)
                .await?
                .rows_affected();
        }
    }
    touch_album(&state, id).await?;
    Ok(Json(json!({ "added": added })))
}

async fn remove_album_items(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<Ids>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let row = album_write(&state, &user, id).await?;
    let mut removed = 0;
    for item in body.ids.iter().take(MAX_BULK) {
        // Contributors can remove only what they added.
        let q = if row.role == "owner" {
            sqlx::query("DELETE FROM media_album_items WHERE album_id = ? AND item_id = ?").bind(id).bind(item)
        } else {
            sqlx::query("DELETE FROM media_album_items WHERE album_id = ? AND item_id = ? AND added_by = ?").bind(id).bind(item).bind(user.id)
        };
        removed += q.execute(&state.db).await?.rows_affected();
    }
    touch_album(&state, id).await?;
    Ok(Json(json!({ "removed": removed })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Member {
    user_id: i64,
    role: String,
}

async fn set_members(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Json(members): Json<Vec<Member>>) -> ApiResult<StatusCode> {
    user.require_scope("read")?;
    album_owner(&state, &user, id).await?;
    if members.len() > 100 || members.iter().any(|m| !matches!(m.role.as_str(), "viewer" | "contributor") || m.user_id == user.id) {
        return Err(AppError::BadRequest("members must be other accounts, as viewer or contributor".into()));
    }
    let mut tx = state.db.begin().await?;
    sqlx::query("DELETE FROM media_album_members WHERE album_id = ?").bind(id).execute(&mut *tx).await?;
    for m in &members {
        let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE id = ?").bind(m.user_id).fetch_optional(&mut *tx).await?;
        if exists.is_none() {
            return Err(AppError::BadRequest("unknown account".into()));
        }
        sqlx::query("INSERT INTO media_album_members (album_id, user_id, role) VALUES (?, ?, ?)").bind(id).bind(m.user_id).bind(&m.role).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    touch_album(&state, id).await?;
    db::audit(&state.db, Some(&user.username), "gallery.album_members", Some(&format!("album {id}: {} member(s)", members.len())), None).await;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Duplicates
// ---------------------------------------------------------------------------

#[derive(FromRow, Clone)]
struct DupRow {
    id: i64,
    size: i64,
    content_hash: Option<String>,
    phash: Option<i64>,
}

/// Pairs within this many differing bits of the 64-bit hash count as similar.
const SIMILAR_BITS: u32 = 5;

/// Groups of exact copies (same bytes) and of similar photos (resized,
/// recompressed, lightly edited). Nothing is ever removed automatically.
async fn duplicates(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let sql = format!(
        "SELECT i.id, i.size, i.content_hash, i.phash FROM media_items i JOIN media_libraries l ON l.id = i.library_id
         WHERE i.trash_id IS NULL AND i.live_part = 0 AND {} AND (i.content_hash IS NOT NULL OR i.phash IS NOT NULL)",
        can_edit_sql(&user)
    );
    let rows: Vec<DupRow> = sqlx::query_as(&sql).fetch_all(&state.db).await?;
    let ignored: HashSet<(i64, i64)> = sqlx::query_as::<_, (i64, i64)>("SELECT a, b FROM media_duplicate_ignores").fetch_all(&state.db).await?.into_iter().collect();
    let groups = tokio::task::spawn_blocking(move || group_duplicates(&rows, &ignored)).await.map_err(|e| AppError::Internal(e.into()))?;
    let mut out = Vec::new();
    for (kind, ids) in groups.into_iter().take(500) {
        let mut sql = QueryBuilder::<Sqlite>::new(COLUMNS);
        sql.push_bind(user.id).push(" WHERE i.id IN (");
        let mut list = sql.separated(", ");
        for id in &ids {
            list.push_bind(*id);
        }
        sql.push(") ORDER BY i.size DESC, i.width * i.height DESC");
        let items: Vec<GalleryItem> = sql.build_query_as().fetch_all(&state.db).await?;
        if items.len() > 1 {
            out.push(json!({ "kind": kind, "items": items }));
        }
    }
    Ok(Json(json!({ "groups": out })))
}

fn group_duplicates(rows: &[DupRow], ignored: &HashSet<(i64, i64)>) -> Vec<(&'static str, Vec<i64>)> {
    let mut groups = Vec::new();
    let mut in_exact: HashSet<i64> = HashSet::new();
    let mut by_hash: HashMap<(&str, i64), Vec<i64>> = HashMap::new();
    for r in rows {
        if let Some(h) = r.content_hash.as_deref() {
            by_hash.entry((h, r.size)).or_default().push(r.id);
        }
    }
    for ids in by_hash.into_values().filter(|ids| ids.len() > 1) {
        in_exact.extend(ids.iter().copied());
        groups.push(("exact", ids));
    }
    // Similar: union pairs within SIMILAR_BITS. Six 11-bit bands: two hashes
    // that close share at least one band exactly (pigeonhole), so only
    // band-mates are compared.
    let hashed: Vec<(i64, u64)> = rows.iter().filter_map(|r| r.phash.map(|p| (r.id, p as u64))).collect();
    let mut parent: HashMap<i64, i64> = hashed.iter().map(|(id, _)| (*id, *id)).collect();
    fn find(p: &mut HashMap<i64, i64>, x: i64) -> i64 {
        let mut root = x;
        while p[&root] != root {
            root = p[&root];
        }
        let mut cur = x;
        while p[&cur] != root {
            let next = p[&cur];
            p.insert(cur, root);
            cur = next;
        }
        root
    }
    let mut checked: HashSet<(i64, i64)> = HashSet::new();
    for band in 0..6u32 {
        let shift = band * 11;
        let mut buckets: HashMap<u64, Vec<usize>> = HashMap::new();
        for (n, (_, h)) in hashed.iter().enumerate() {
            buckets.entry((h >> shift) & 0x7FF).or_default().push(n);
        }
        for members in buckets.values().filter(|m| m.len() > 1 && m.len() <= 5000) {
            for (x, &a) in members.iter().enumerate() {
                for &b in &members[x + 1..] {
                    let (ia, ha) = hashed[a];
                    let (ib, hb) = hashed[b];
                    let key = (ia.min(ib), ia.max(ib));
                    if (ha ^ hb).count_ones() > SIMILAR_BITS || ignored.contains(&key) || !checked.insert(key) {
                        continue;
                    }
                    let (ra, rb) = (find(&mut parent, ia), find(&mut parent, ib));
                    if ra != rb {
                        parent.insert(ra, rb);
                    }
                }
            }
        }
    }
    let mut similar: HashMap<i64, Vec<i64>> = HashMap::new();
    for (id, _) in &hashed {
        let root = find(&mut parent, *id);
        similar.entry(root).or_default().push(*id);
    }
    for ids in similar.into_values().filter(|ids| ids.len() > 1) {
        // Groups made only of exact copies are already listed.
        if ids.iter().all(|id| in_exact.contains(id)) {
            continue;
        }
        groups.push(("similar", ids));
    }
    groups.sort_by_key(|(kind, ids)| (*kind != "exact", std::cmp::Reverse(ids.len())));
    groups
}

async fn ignore_duplicates(user: AuthUser, State(state): State<AppState>, Json(body): Json<Ids>) -> ApiResult<StatusCode> {
    user.require_scope("read")?;
    if body.ids.len() < 2 || body.ids.len() > 50 {
        return Err(AppError::BadRequest("choose 2 to 50 items".into()));
    }
    for id in &body.ids {
        can_see(&state, &user, *id).await?;
    }
    for (n, a) in body.ids.iter().enumerate() {
        for b in &body.ids[n + 1..] {
            sqlx::query("INSERT OR IGNORE INTO media_duplicate_ignores (a, b) VALUES (?, ?)").bind(a.min(b)).bind(a.max(b)).execute(&state.db).await?;
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Uploads
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct CheckFile {
    name: String,
    size: i64,
}

#[derive(Deserialize)]
struct UploadCheck {
    files: Vec<CheckFile>,
}

/// Which files are already in Gallery (same name and size), so they can be skipped.
async fn upload_check(user: AuthUser, State(state): State<AppState>, Json(body): Json<UploadCheck>) -> ApiResult<Json<Vec<Option<i64>>>> {
    user.require_scope("read")?;
    if body.files.len() > 5000 {
        return Err(AppError::BadRequest("check at most 5,000 files at a time".into()));
    }
    let sql = format!("SELECT i.id FROM media_items i JOIN media_libraries l ON l.id = i.library_id WHERE i.size = ? AND lower(i.name) = lower(?) AND i.trash_id IS NULL AND {VISIBLE} LIMIT 1");
    let mut out = Vec::with_capacity(body.files.len());
    for f in &body.files {
        out.push(sqlx::query_scalar::<_, i64>(&sql).bind(f.size).bind(&f.name).bind(user.id).bind(user.id).bind(user.id).fetch_optional(&state.db).await?);
    }
    Ok(Json(out))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UploadQuery {
    /// Sub-folder inside the library, `""` for its top level.
    #[serde(default)]
    folder: String,
    name: String,
    #[serde(default)]
    offset: u64,
    total: Option<u64>,
    /// The file's own modification time (ms since 1970), kept on the server.
    last_modified: Option<i64>,
}

async fn upload_target(state: &AppState, user: &AuthUser, library: i64, q: &UploadQuery) -> ApiResult<PathBuf> {
    let path: String = sqlx::query_scalar("SELECT path FROM media_libraries WHERE id = ? AND kind = 'gallery' AND owner_id = ?")
        .bind(library)
        .bind(user.id)
        .fetch_optional(&state.db)
        .await?
        .ok_or(AppError::NotFound)?;
    let name = q.name.trim();
    if crate::media::classify("gallery", std::path::Path::new(name)).is_none() {
        return Err(AppError::BadRequest(format!("{name} is not a photo or video Gallery can show")));
    }
    let folder = q.folder.trim_matches('/');
    let dir = if folder.is_empty() { path } else { format!("{}/{folder}", path.trim_end_matches('/')) };
    indexer::normalize_path(&format!("{dir}/{name}"))?;
    let state = state.clone();
    let name = name.to_owned();
    tokio::task::spawn_blocking(move || {
        let base = indexer::resolve_visible(&state, &dir).or_else(|err| {
            // Create a missing sub-folder (for example a dated import folder).
            if matches!(err, AppError::NotFound) {
                let root = files::Root::open(&state)?;
                let mut p = root.existing("/")?;
                for part in dir.split('/').filter(|p| !p.is_empty()) {
                    p.push(part);
                }
                std::fs::create_dir_all(&p).map_err(|e| AppError::Internal(e.into()))?;
                indexer::resolve_visible(&state, &dir)
            } else {
                Err(err)
            }
        })?;
        Ok(base.join(name))
    })
    .await
    .map_err(|e| AppError::Internal(e.into()))?
}

async fn upload_status(user: AuthUser, State(state): State<AppState>, Path(library): Path<i64>, Query(q): Query<UploadQuery>) -> ApiResult<Json<Value>> {
    user.require_scope("files")?;
    let target = upload_target(&state, &user, library, &q).await?;
    let received = tokio::fs::metadata(files::partial_path(&target)).await.map(|m| m.len()).unwrap_or(0);
    Ok(Json(json!({ "received": received, "exists": target.exists() })))
}

async fn upload_chunk(user: AuthUser, State(state): State<AppState>, Path(library): Path<i64>, Query(q): Query<UploadQuery>, body: Bytes) -> ApiResult<Json<Value>> {
    user.require_scope("files")?;
    let total = q.total.ok_or_else(|| AppError::BadRequest("total size is required".into()))?;
    let target = upload_target(&state, &user, library, &q).await?;
    let (received, finished) = files::append_chunk(&target, q.offset, total, &body).await?;
    let Some(path) = finished else {
        return Ok(Json(json!({ "received": received, "done": false })));
    };
    if let Some(ms) = q.last_modified.filter(|ms| *ms > 0) {
        let when = std::time::UNIX_EPOCH + Duration::from_millis(ms as u64);
        let p = path.clone();
        let _ = tokio::task::spawn_blocking(move || std::fs::File::options().write(true).open(&p).and_then(|f| f.set_modified(when))).await;
    }
    let root = files::Root::open(&state)?;
    let virtual_path = root.to_virtual(&path);
    db::audit(&state.db, Some(&user.username), "gallery.upload", Some(&virtual_path), None).await;
    Ok(Json(json!({ "received": received, "done": true, "path": virtual_path })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn similar_photos_group_and_ignored_pairs_split() {
        let row = |id, size, hash: Option<&str>, phash: Option<u64>| DupRow { id, size, content_hash: hash.map(str::to_owned), phash: phash.map(|p| p as i64) };
        let base = 0xF0F0_F0F0_1234_5678u64;
        let rows = vec![
            row(1, 100, Some("aa"), Some(base)),
            row(2, 100, Some("aa"), Some(base)),
            row(3, 80, Some("bb"), Some(base ^ 0b1011)),
            row(4, 90, Some("cc"), Some(!base)),
            row(5, 70, None, Some(base ^ (1 << 63) ^ (1 << 40))),
        ];
        let groups = group_duplicates(&rows, &HashSet::new());
        assert_eq!(groups[0], ("exact", vec![1, 2]));
        let similar = groups.iter().find(|(k, _)| *k == "similar").unwrap();
        let mut ids = similar.1.clone();
        ids.sort();
        assert_eq!(ids, vec![1, 2, 3, 5]);
        let ignored: HashSet<(i64, i64)> = [(1, 5), (2, 5), (3, 5)].into_iter().collect();
        let groups = group_duplicates(&rows, &ignored);
        let similar = groups.iter().find(|(k, _)| *k == "similar").unwrap();
        assert!(!similar.1.contains(&5));
    }

    #[test]
    fn memories_find_this_day_and_trips() {
        let day = |y: i32, m: u8, d: u8| time::Date::from_calendar_date(y, time::Month::try_from(m).unwrap(), d).unwrap().midnight().assume_utc().unix_timestamp() + 12 * 3600;
        let mut rows = Vec::new();
        let mut id = 0;
        let mut add = |t: i64, country: &str, place: &str| {
            id += 1;
            rows.push(Dated { id, taken_at: t, country: Some(country.into()), place: Some(place.into()), thumb: Some(1) });
        };
        for n in 0..20 {
            add(day(2023, 1, 1) + n * 86_400 * 7, "Germany", "Berlin, Germany");
        }
        for n in 0..6 {
            add(day(2024, 3, 10) + n * 43_200, "Portugal", "Lisbon, Lisbon, Portugal");
        }
        add(day(2022, 6, 15), "Germany", "Berlin, Germany");
        add(day(2022, 6, 15) + 60, "Germany", "Berlin, Germany");
        rows.sort_by_key(|r| r.taken_at);
        let today = time::Date::from_calendar_date(2025, time::Month::June, 15).unwrap();
        let m = build_memories(&rows, today);
        assert_eq!(m[0].kind, "on_this_day");
        assert_eq!(m[0].title, "3 years ago");
        assert_eq!(m[0].count, 2);
        let trip = m.iter().find(|x| x.kind == "trip").unwrap();
        assert_eq!(trip.title, "Trip to Portugal");
        assert_eq!(trip.count, 6);
        assert!(trip.subtitle.contains("Lisbon"), "{}", trip.subtitle);
    }
}
