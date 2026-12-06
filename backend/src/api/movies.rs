//! Feather Movies: home rows (continue watching, next up, recently added,
//! watchlist, collections, genres), movies, shows with seasons and episodes,
//! details with streams, subtitles, chapters, intro/credits markers and
//! trickplay, watched state and progress, parental age limits, artwork,
//! subtitles as WebVTT, HLS streaming and watch-together rooms.

use std::{
    collections::HashMap,
    sync::Mutex,
};

use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Query, Request, State, WebSocketUpgrade, ws::Message},
    http::{HeaderValue, StatusCode, header},
    response::Response,
    routing::{get, post, put},
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{FromRow, QueryBuilder, Sqlite};
use tokio::sync::broadcast;

use super::files;
use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    media::{hls, indexer},
    state::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/home", get(home))
        .route("/browse", get(browse))
        .route("/shows", get(shows))
        .route("/shows/{id}", get(show))
        .route("/shows/{id}/art/{kind}", get(show_art))
        .route("/shows/{id}/watched", post(show_watched))
        .route("/collections", get(collections))
        .route("/genres", get(genres))
        .route("/limits", get(limits).put(set_limit))
        .route("/details/{id}", get(details))
        .route("/details/{id}/art/{kind}", get(item_art))
        .route("/details/{id}/watched", put(watched))
        .route("/details/{id}/progress", put(progress))
        .route("/details/{id}/subtitles/{key}", get(subtitle))
        .route("/details/{id}/trickplay/{n}", get(trickplay))
        .route("/details/{id}/hls", post(start_hls))
        .route("/hls/{session}/index.m3u8", get(hls_playlist))
        .route("/hls/{session}/{segment}", get(hls_segment).delete(hls_stop))
        .route("/together", post(create_room))
        .route("/together/{room}", get(join_room))
        .route("/together/{room}/item", get(room_item))
}

// ---------------------------------------------------------------------------
// Access and parental limits
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Copy, Default)]
#[serde(rename_all = "camelCase")]
pub struct Limit {
    /// Highest minimum age allowed; `None` means no limit.
    pub max_age: Option<i64>,
    /// Also hide videos without a rating.
    pub block_unrated: bool,
}

fn limit_key(user: i64) -> String {
    format!("movie_limit:{user}")
}

pub async fn limit_for(state: &AppState, user: i64) -> Limit {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(limit_key(user)).fetch_optional(&state.db).await.ok().flatten();
    raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default()
}

/// Visible movie items: own or shared library, not binned, within the age limit.
fn push_access(sql: &mut QueryBuilder<'_, Sqlite>, user: i64, limit: Limit) {
    sql.push(" WHERE l.kind = 'movies' AND i.trash_id IS NULL AND (l.owner_id = ").push_bind(user).push(" OR l.shared = 1)");
    if let Some(age) = limit.max_age {
        sql.push(" AND (m.min_age <= ").push_bind(age);
        sql.push(if limit.block_unrated { ")" } else { " OR m.min_age IS NULL)" });
    }
}

/// Used by the shared media endpoints so blocked videos cannot be played or downloaded.
pub async fn allowed(state: &AppState, user: i64, item: i64) -> ApiResult<()> {
    let limit = limit_for(state, user).await;
    if limit.max_age.is_none() {
        return Ok(());
    }
    let age: Option<Option<i64>> = sqlx::query_scalar("SELECT min_age FROM video_meta WHERE item_id = ?").bind(item).fetch_optional(&state.db).await?;
    let ok = match age.flatten() {
        Some(a) => a <= limit.max_age.unwrap_or(i64::MAX),
        None => !limit.block_unrated,
    };
    if ok { Ok(()) } else { Err(AppError::NotFound) }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UserLimit {
    id: i64,
    username: String,
    #[serde(flatten)]
    limit: Limit,
}

async fn limits(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let own = limit_for(&state, user.id).await;
    if user.role != "admin" {
        return Ok(Json(json!({ "own": own })));
    }
    let users: Vec<(i64, String)> = sqlx::query_as("SELECT id, username FROM users ORDER BY username").fetch_all(&state.db).await?;
    let mut list = Vec::new();
    for (id, username) in users {
        list.push(UserLimit { id, username, limit: limit_for(&state, id).await });
    }
    Ok(Json(json!({ "own": own, "users": list })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetLimit {
    user_id: i64,
    max_age: Option<i64>,
    #[serde(default)]
    block_unrated: bool,
}

async fn set_limit(user: AuthUser, State(state): State<AppState>, Json(b): Json<SetLimit>) -> ApiResult<StatusCode> {
    user.require_admin()?;
    if b.max_age.is_some_and(|a| !(0..=21).contains(&a)) {
        return Err(AppError::BadRequest("the age limit must be 0 to 21".into()));
    }
    if b.user_id == user.id {
        return Err(AppError::BadRequest("you cannot limit your own account".into()));
    }
    sqlx::query("INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value")
        .bind(limit_key(b.user_id))
        .bind(serde_json::to_string(&Limit { max_age: b.max_age, block_unrated: b.block_unrated }).unwrap_or_default())
        .execute(&state.db)
        .await?;
    db::audit(&state.db, Some(&user.username), "movies.age_limit", Some(&format!("user {}", b.user_id)), None).await;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Cards
// ---------------------------------------------------------------------------

#[derive(Serialize, FromRow, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    pub id: i64,
    pub kind: String,
    pub title: String,
    pub year: Option<i64>,
    pub genres: String,
    pub content_rating: Option<String>,
    pub duration: Option<f64>,
    pub thumb: Option<i64>,
    pub has_backdrop: bool,
    pub position: f64,
    pub completed: bool,
    pub favorite: bool,
    pub show_id: Option<i64>,
    pub show_title: Option<String>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub added_at: Option<i64>,
    pub plot: Option<String>,
    pub collection: Option<String>,
}

const CARD: &str = "SELECT i.id, m.kind, m.title, m.year, m.genres, m.content_rating, i.duration, NULLIF(i.thumb_version, 0) AS thumb,
    (m.backdrop IS NOT NULL) AS has_backdrop, COALESCE(s.position, 0.0) AS position, COALESCE(s.completed, 0) = 1 AS completed,
    COALESCE(s.favorite, 0) = 1 AS favorite, m.show_id, sh.title AS show_title, m.season, m.episode, i.added_at, m.plot, m.collection
    FROM media_items i JOIN media_libraries l ON l.id = i.library_id JOIN video_meta m ON m.item_id = i.id
    LEFT JOIN video_shows sh ON sh.id = m.show_id LEFT JOIN media_state s ON s.item_id = i.id AND s.user_id = ";

async fn cards(state: &AppState, user: i64, extra: impl FnOnce(&mut QueryBuilder<'_, Sqlite>)) -> ApiResult<Vec<Card>> {
    let limit = limit_for(state, user).await;
    let mut sql = QueryBuilder::<Sqlite>::new(CARD);
    sql.push_bind(user);
    push_access(&mut sql, user, limit);
    extra(&mut sql);
    Ok(sql.build_query_as().fetch_all(&state.db).await?)
}

#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
struct ShowCard {
    id: i64,
    title: String,
    year: Option<i64>,
    genres: String,
    has_poster: bool,
    has_backdrop: bool,
    cover_item: Option<i64>,
    cover_thumb: Option<i64>,
    episodes: i64,
    watched: i64,
    seasons: i64,
    last_added: Option<i64>,
}

async fn show_cards(state: &AppState, user: i64, only: Option<i64>) -> ApiResult<Vec<ShowCard>> {
    let limit = limit_for(state, user).await;
    let mut sql = QueryBuilder::<Sqlite>::new(
        "SELECT sh.id, sh.title, sh.year, sh.genres, sh.poster IS NOT NULL AS has_poster, sh.backdrop IS NOT NULL AS has_backdrop,
            min(i.id) AS cover_item, NULL AS cover_thumb, count(*) AS episodes, sum(COALESCE(s.completed, 0)) AS watched,
            count(DISTINCT m.season) AS seasons, max(i.added_at) AS last_added
         FROM media_items i JOIN media_libraries l ON l.id = i.library_id JOIN video_meta m ON m.item_id = i.id JOIN video_shows sh ON sh.id = m.show_id
         LEFT JOIN media_state s ON s.item_id = i.id AND s.user_id = ",
    );
    sql.push_bind(user);
    push_access(&mut sql, user, limit);
    if let Some(id) = only {
        sql.push(" AND sh.id = ").push_bind(id);
    }
    sql.push(" GROUP BY sh.id ORDER BY sh.title COLLATE NOCASE");
    let mut rows: Vec<ShowCard> = sql.build_query_as().fetch_all(&state.db).await?;
    for r in &mut rows {
        if let Some(item) = r.cover_item {
            r.cover_thumb = sqlx::query_scalar("SELECT NULLIF(thumb_version, 0) FROM media_items WHERE id = ?").bind(item).fetch_one(&state.db).await?;
        }
    }
    Ok(rows)
}

async fn next_up(state: &AppState, user: i64) -> ApiResult<Vec<Card>> {
    // Shows with watched episodes: the first unwatched episode after the last one watched.
    let shows: Vec<(i64, i64, i64)> = sqlx::query_as(
        "SELECT m.show_id, m.season, m.episode FROM media_state s JOIN video_meta m ON m.item_id = s.item_id
         WHERE s.user_id = ? AND m.show_id IS NOT NULL AND (s.completed = 1 OR s.position > 0)
         ORDER BY COALESCE(s.completed_at, s.played_at) DESC LIMIT 200",
    )
    .bind(user)
    .fetch_all(&state.db)
    .await?;
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (show, season, episode) in shows {
        if !seen.insert(show) || out.len() >= 20 {
            continue;
        }
        let next = cards(state, user, |sql| {
            sql.push(" AND m.show_id = ").push_bind(show).push(" AND COALESCE(s.completed, 0) = 0 AND (m.season > ").push_bind(season);
            sql.push(" OR (m.season = ").push_bind(season).push(" AND m.episode >= ").push_bind(episode).push(")) ORDER BY m.season, m.episode LIMIT 1");
        })
        .await?;
        out.extend(next);
    }
    Ok(out)
}

async fn home(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let continue_watching = cards(&state, user.id, |sql| {
        sql.push(" AND s.position > 30 AND COALESCE(s.completed, 0) = 0 ORDER BY s.played_at DESC LIMIT 20");
    })
    .await?;
    let next = next_up(&state, user.id).await?;
    let recent_movies = cards(&state, user.id, |sql| {
        sql.push(" AND m.kind = 'movie' ORDER BY i.added_at DESC LIMIT 24");
    })
    .await?;
    let recent_episodes = cards(&state, user.id, |sql| {
        sql.push(" AND m.kind = 'episode' ORDER BY i.added_at DESC LIMIT 24");
    })
    .await?;
    let watchlist = cards(&state, user.id, |sql| {
        sql.push(" AND s.favorite = 1 AND COALESCE(s.completed, 0) = 0 ORDER BY s.played_at DESC, i.added_at DESC LIMIT 24");
    })
    .await?;
    // Hero: recent movies with a backdrop first.
    let mut hero: Vec<Card> = recent_movies.iter().filter(|c| c.has_backdrop && !c.completed).take(5).cloned().collect();
    if hero.is_empty() {
        hero = recent_movies.iter().take(3).cloned().collect();
    }
    let counts: (i64, i64) = {
        let limit = limit_for(&state, user.id).await;
        let mut sql = QueryBuilder::<Sqlite>::new(
            "SELECT sum(m.kind = 'movie'), count(DISTINCT m.show_id) FROM media_items i JOIN media_libraries l ON l.id = i.library_id JOIN video_meta m ON m.item_id = i.id",
        );
        push_access(&mut sql, user.id, limit);
        let row: (Option<i64>, i64) = sql.build_query_as().fetch_one(&state.db).await?;
        (row.0.unwrap_or(0), row.1)
    };
    Ok(Json(json!({
        "hero": hero, "continueWatching": continue_watching, "nextUp": next, "recentMovies": recent_movies,
        "recentEpisodes": recent_episodes, "watchlist": watchlist, "counts": { "movies": counts.0, "shows": counts.1 },
    })))
}

#[derive(Deserialize)]
struct BrowseQuery {
    /// movie (default) or episode
    kind: Option<String>,
    genre: Option<String>,
    year: Option<i64>,
    collection: Option<String>,
    #[serde(default)]
    q: String,
    /// title, added, year, duration
    sort: Option<String>,
    #[serde(default)]
    unwatched: bool,
    #[serde(default)]
    watchlist: bool,
    #[serde(default)]
    offset: i64,
    limit: Option<i64>,
}

async fn browse(user: AuthUser, State(state): State<AppState>, Query(q): Query<BrowseQuery>) -> ApiResult<Json<Vec<Card>>> {
    user.require_scope("read")?;
    let limit = q.limit.unwrap_or(300).clamp(1, 2000);
    let kind = match q.kind.as_deref().unwrap_or("movie") {
        "movie" => "movie",
        "episode" => "episode",
        "all" => "%",
        _ => return Err(AppError::BadRequest("kind must be movie, episode or all".into())),
    };
    let order = match q.sort.as_deref().unwrap_or("title") {
        "title" => " ORDER BY m.sort_title",
        "added" => " ORDER BY i.added_at DESC",
        "year" => " ORDER BY m.year DESC, m.sort_title",
        "duration" => " ORDER BY i.duration DESC",
        _ => return Err(AppError::BadRequest("unknown sort order".into())),
    };
    if q.q.len() > 200 {
        return Err(AppError::BadRequest("search is too long".into()));
    }
    Ok(Json(
        cards(&state, user.id, |sql| {
            sql.push(" AND m.kind LIKE ").push_bind(kind);
            if let Some(g) = q.genre.as_deref() {
                sql.push(" AND EXISTS (SELECT 1 FROM json_each(m.genres) WHERE value = ").push_bind(g.to_owned()).push(")");
            }
            if let Some(y) = q.year {
                sql.push(" AND m.year = ").push_bind(y);
            }
            if let Some(c) = q.collection.as_deref() {
                sql.push(" AND m.collection = ").push_bind(c.to_owned());
            }
            if q.unwatched {
                sql.push(" AND COALESCE(s.completed, 0) = 0");
            }
            if q.watchlist {
                sql.push(" AND s.favorite = 1");
            }
            let text = q.q.trim();
            if !text.is_empty() {
                sql.push(" AND (instr(lower(m.title), lower(").push_bind(text.to_owned()).push(")) > 0 OR instr(lower(COALESCE(sh.title, '')), lower(")
                    .push_bind(text.to_owned())
                    .push(")) > 0 OR instr(lower(m.cast_names), lower(")
                    .push_bind(text.to_owned())
                    .push(")) > 0 OR instr(lower(COALESCE(m.director, '')), lower(")
                    .push_bind(text.to_owned())
                    .push(")) > 0)");
            }
            sql.push(order).push(" LIMIT ").push_bind(limit).push(" OFFSET ").push_bind(q.offset.max(0));
        })
        .await?,
    ))
}

async fn shows(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Vec<ShowCard>>> {
    user.require_scope("read")?;
    Ok(Json(show_cards(&state, user.id, None).await?))
}

async fn show(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let card = show_cards(&state, user.id, Some(id)).await?.into_iter().next().ok_or(AppError::NotFound)?;
    let (plot, rating): (Option<String>, Option<String>) = sqlx::query_as("SELECT plot, content_rating FROM video_shows WHERE id = ?").bind(id).fetch_one(&state.db).await?;
    let episodes = cards(&state, user.id, |sql| {
        sql.push(" AND m.show_id = ").push_bind(id).push(" ORDER BY m.season, m.episode, m.sort_title");
    })
    .await?;
    let mut seasons: Vec<Value> = Vec::new();
    let mut by: std::collections::BTreeMap<i64, Vec<Card>> = Default::default();
    for e in episodes.iter().cloned() {
        by.entry(e.season.unwrap_or(0)).or_default().push(e);
    }
    for (n, eps) in by {
        seasons.push(json!({ "season": n, "episodes": eps }));
    }
    let next = episodes.iter().find(|e| !e.completed).cloned();
    Ok(Json(json!({ "show": card, "plot": plot, "contentRating": rating, "seasons": seasons, "nextUp": next })))
}

#[derive(Deserialize)]
struct Watched {
    watched: bool,
    season: Option<i64>,
}

async fn set_watched(state: &AppState, user: i64, item: i64, on: bool) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO media_state (user_id, item_id, completed, completed_at, position, played_at) VALUES (?, ?, ?, ?, 0, ?)
         ON CONFLICT (user_id, item_id) DO UPDATE SET completed = excluded.completed, completed_at = excluded.completed_at, position = 0,
            played_at = COALESCE(excluded.played_at, media_state.played_at)",
    )
    .bind(user)
    .bind(item)
    .bind(on)
    .bind(on.then(db::now))
    .bind(on.then(db::now))
    .execute(&state.db)
    .await?;
    Ok(())
}

async fn visible(state: &AppState, user: i64, item: i64) -> ApiResult<Card> {
    cards(state, user, |sql| {
        sql.push(" AND i.id = ").push_bind(item);
    })
    .await?
    .into_iter()
    .next()
    .ok_or(AppError::NotFound)
}

async fn watched(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Json(b): Json<Watched>) -> ApiResult<StatusCode> {
    user.require_scope("read")?;
    visible(&state, user.id, id).await?;
    set_watched(&state, user.id, id, b.watched).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn show_watched(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Json(b): Json<Watched>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let eps = cards(&state, user.id, |sql| {
        sql.push(" AND m.show_id = ").push_bind(id);
        if let Some(s) = b.season {
            sql.push(" AND m.season = ").push_bind(s);
        }
    })
    .await?;
    for e in &eps {
        set_watched(&state, user.id, e.id, b.watched).await?;
    }
    Ok(Json(json!({ "count": eps.len() })))
}

#[derive(Deserialize)]
struct Progress {
    position: f64,
}

/// Saves the playback position; 90 % or more counts as watched.
async fn progress(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Json(p): Json<Progress>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let card = visible(&state, user.id, id).await?;
    if !p.position.is_finite() || p.position < 0.0 {
        return Err(AppError::BadRequest("invalid position".into()));
    }
    let duration = card.duration.unwrap_or(0.0);
    let credits: Option<Option<f64>> = sqlx::query_scalar("SELECT credits_start FROM video_meta WHERE item_id = ?").bind(id).fetch_optional(&state.db).await?;
    let done_at = credits.flatten().unwrap_or(duration * 0.9);
    let done = duration > 0.0 && p.position >= done_at;
    sqlx::query(
        "INSERT INTO media_state (user_id, item_id, position, played_at, completed, completed_at) VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT (user_id, item_id) DO UPDATE SET position = excluded.position, played_at = excluded.played_at,
            completed = CASE WHEN excluded.completed = 1 THEN 1 ELSE media_state.completed END,
            completed_at = COALESCE(excluded.completed_at, media_state.completed_at)",
    )
    .bind(user.id)
    .bind(id)
    .bind(if done { 0.0 } else { p.position })
    .bind(db::now())
    .bind(done)
    .bind(done.then(db::now))
    .execute(&state.db)
    .await?;
    Ok(Json(json!({ "completed": done })))
}

async fn collections(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let all = cards(&state, user.id, |sql| {
        sql.push(" AND m.collection IS NOT NULL ORDER BY m.collection, m.year");
    })
    .await?;
    let mut groups: Vec<(String, Vec<Card>)> = Vec::new();
    for c in all {
        let name = c.collection.clone().unwrap_or_default();
        match groups.last_mut() {
            Some((n, v)) if *n == name => v.push(c),
            _ => groups.push((name, vec![c])),
        }
    }
    Ok(Json(json!(groups.into_iter().map(|(name, items)| json!({ "name": name, "items": items })).collect::<Vec<_>>())))
}

async fn genres(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let all = cards(&state, user.id, |sql| {
        sql.push(" AND m.kind = 'movie'");
    })
    .await?;
    let mut counts: HashMap<String, i64> = HashMap::new();
    for c in &all {
        for g in serde_json::from_str::<Vec<String>>(&c.genres).unwrap_or_default() {
            *counts.entry(g).or_default() += 1;
        }
    }
    let mut list: Vec<(String, i64)> = counts.into_iter().collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    Ok(Json(json!(list.into_iter().map(|(name, count)| json!({"name": name, "count": count})).collect::<Vec<_>>())))
}

// ---------------------------------------------------------------------------
// Details, artwork, subtitles and trickplay
// ---------------------------------------------------------------------------

#[derive(FromRow)]
struct Full {
    root: String,
    relative_path: String,
    name: String,
    plot: Option<String>,
    tagline: Option<String>,
    director: Option<String>,
    cast_names: String,
    studio: Option<String>,
    intro_start: Option<f64>,
    intro_end: Option<f64>,
    credits_start: Option<f64>,
    trickplay: i64,
    trickplay_interval: Option<f64>,
    poster: Option<String>,
    backdrop: Option<String>,
    container: Option<String>,
    video_codec: Option<String>,
    audio_codec: Option<String>,
    pix_fmt: Option<String>,
    hdr: Option<bool>,
    width: Option<i64>,
    height: Option<i64>,
    audio_tracks: Option<String>,
    subtitle_tracks: Option<String>,
    chapters: Option<String>,
}

async fn full(state: &AppState, id: i64) -> ApiResult<Full> {
    Ok(sqlx::query_as(
        "SELECT l.path AS root, i.relative_path, i.name, m.plot, m.tagline, m.director, m.cast_names, m.studio, m.intro_start, m.intro_end,
            m.credits_start, m.trickplay, m.trickplay_interval, m.poster, m.backdrop, v.container, v.video_codec, v.audio_codec, v.pix_fmt,
            v.hdr, i.width, i.height, v.audio_tracks, v.subtitle_tracks, v.chapters
         FROM media_items i JOIN media_libraries l ON l.id = i.library_id JOIN video_meta m ON m.item_id = i.id LEFT JOIN media_video v ON v.item_id = i.id
         WHERE i.id = ?",
    )
    .bind(id)
    .fetch_one(&state.db)
    .await?)
}

/// Picture subtitles cannot become WebVTT and must be burned in.
fn bitmap_sub(codec: &str) -> bool {
    matches!(codec, "hdmv_pgs_subtitle" | "dvd_subtitle" | "dvb_subtitle" | "xsub")
}

async fn library_file(state: &AppState, root: &str, rel: &str) -> ApiResult<std::path::PathBuf> {
    let vp = format!("{}/{rel}", root.trim_end_matches('/'));
    let st = state.clone();
    tokio::task::spawn_blocking(move || indexer::resolve_visible(&st, &vp)).await.map_err(|e| AppError::Internal(e.into()))?
}

/// External subtitle files next to the video: `<name>.srt`, `<name>.en.srt`, `<name>.forced.vtt`…
fn sidecar_subs(video: &std::path::Path) -> Vec<(String, std::path::PathBuf)> {
    let Some(dir) = video.parent() else { return Vec::new() };
    let stem = video.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let lower = name.to_lowercase();
        if !(lower.ends_with(".srt") || lower.ends_with(".vtt") || lower.ends_with(".ass") || lower.ends_with(".ssa")) || !name.starts_with(&stem) {
            continue;
        }
        if e.metadata().is_ok_and(|m| m.is_file() && m.len() <= 8 * 1024 * 1024) {
            let label = name[stem.len()..].rsplit_once('.').map(|(l, _)| l.trim_start_matches('.').to_owned()).unwrap_or_default();
            out.push((label, e.path()));
        }
    }
    out.sort();
    out
}

async fn details(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let card = visible(&state, user.id, id).await?;
    let f = full(&state, id).await?;
    let audio: Vec<Value> = serde_json::from_str(f.audio_tracks.as_deref().unwrap_or("[]")).unwrap_or_default();
    let subs: Vec<Value> = serde_json::from_str(f.subtitle_tracks.as_deref().unwrap_or("[]")).unwrap_or_default();
    let chapters: Value = serde_json::from_str(f.chapters.as_deref().unwrap_or("[]")).unwrap_or(Value::Array(Vec::new()));
    let path = library_file(&state, &f.root, &f.relative_path).await?;
    let external = tokio::task::spawn_blocking(move || sidecar_subs(&path)).await.unwrap_or_default();
    let mut subtitles: Vec<Value> = Vec::new();
    for (n, s) in subs.iter().enumerate() {
        let codec = s["codec"].as_str().unwrap_or_default();
        subtitles.push(json!({ "key": format!("e{n}"), "label": s["title"].as_str().or(s["language"].as_str()).unwrap_or("Subtitles"), "language": s["language"], "embedded": true, "bitmap": bitmap_sub(codec), "default": s["default"], "index": n }));
    }
    for (n, (label, _)) in external.iter().enumerate() {
        subtitles.push(json!({ "key": format!("x{n}"), "label": if label.is_empty() { "Subtitles" } else { label.as_str() }, "language": label.split('.').next(), "embedded": false, "bitmap": false }));
    }
    // What the browser can do with it.
    let ext = f.name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let vok = f.video_codec.as_deref().is_none_or(|c| matches!(c, "h264" | "vp9" | "av1" | "vp8")) && f.pix_fmt.as_deref().is_none_or(|p| !p.contains("10")) && !f.hdr.unwrap_or(false);
    let aok = f.audio_codec.as_deref().is_none_or(|c| matches!(c, "aac" | "mp3" | "opus" | "vorbis" | "flac"));
    let playback = if vok && aok && matches!(ext.as_str(), "mp4" | "m4v" | "webm" | "mov") {
        "direct"
    } else if f.video_codec.as_deref() == Some("h264") && f.pix_fmt.as_deref().is_none_or(|p| p == "yuv420p") {
        "remux"
    } else {
        "transcode"
    };
    let next = match (card.show_id, card.season, card.episode) {
        (Some(show), Some(season), Some(ep)) => cards(&state, user.id, |sql| {
            sql.push(" AND m.show_id = ").push_bind(show).push(" AND (m.season > ").push_bind(season).push(" OR (m.season = ").push_bind(season).push(" AND m.episode > ").push_bind(ep).push(")) ORDER BY m.season, m.episode LIMIT 1");
        })
        .await?
        .into_iter()
        .next(),
        _ => None,
    };
    let more = match card.collection.clone() {
        Some(c) => cards(&state, user.id, |sql| {
            sql.push(" AND m.collection = ").push_bind(c).push(" AND i.id <> ").push_bind(id).push(" ORDER BY m.year");
        })
        .await?,
        None => Vec::new(),
    };
    let sprites = if f.trickplay > 0 {
        let dir = crate::media::worker::trickplay_dir(&state.media.cache_dir, id, f.trickplay);
        std::fs::read_dir(dir).map(|d| d.count()).unwrap_or(0)
    } else {
        0
    };
    Ok(Json(json!({
        "item": card, "plot": f.plot, "tagline": f.tagline, "director": f.director,
        "cast": serde_json::from_str::<Value>(&f.cast_names).unwrap_or(Value::Array(Vec::new())), "studio": f.studio,
        "hasPoster": f.poster.is_some(), "hasBackdrop": f.backdrop.is_some(),
        "video": { "container": f.container, "videoCodec": f.video_codec, "audioCodec": f.audio_codec, "hdr": f.hdr, "width": f.width, "height": f.height },
        "audioTracks": audio, "subtitles": subtitles, "chapters": chapters,
        "intro": f.intro_start.zip(f.intro_end).map(|(s, e)| json!({"start": s, "end": e})), "creditsStart": f.credits_start,
        "trickplay": (sprites > 0).then(|| json!({ "version": f.trickplay, "interval": f.trickplay_interval, "sprites": sprites, "columns": 10, "rows": 10, "width": 240 })),
        "playback": playback, "next": next, "collectionItems": more,
    })))
}

async fn serve_art(state: &AppState, root: &str, rel: Option<String>, request: Request) -> ApiResult<Response> {
    let rel = rel.ok_or(AppError::NotFound)?;
    let path = library_file(state, root, &rel).await?;
    let mut response = files::serve_file(path, true, request).await?;
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=3600"));
    response.headers_mut().remove(header::CONTENT_DISPOSITION);
    Ok(response)
}

async fn item_art(user: AuthUser, State(state): State<AppState>, Path((id, kind)): Path<(i64, String)>, request: Request) -> ApiResult<Response> {
    user.require_scope("read")?;
    visible(&state, user.id, id).await?;
    let f = full(&state, id).await?;
    let rel = match kind.as_str() {
        "poster" => f.poster,
        "backdrop" => f.backdrop,
        _ => return Err(AppError::NotFound),
    };
    serve_art(&state, &f.root, rel, request).await
}

async fn show_art(user: AuthUser, State(state): State<AppState>, Path((id, kind)): Path<(i64, String)>, request: Request) -> ApiResult<Response> {
    user.require_scope("read")?;
    show_cards(&state, user.id, Some(id)).await?.into_iter().next().ok_or(AppError::NotFound)?;
    let (root, poster, backdrop): (String, Option<String>, Option<String>) =
        sqlx::query_as("SELECT l.path, sh.poster, sh.backdrop FROM video_shows sh JOIN media_libraries l ON l.id = sh.library_id WHERE sh.id = ?").bind(id).fetch_one(&state.db).await?;
    let rel = match kind.as_str() {
        "poster" => poster,
        "backdrop" => backdrop,
        _ => return Err(AppError::NotFound),
    };
    serve_art(&state, &root, rel, request).await
}

/// SRT → WebVTT: header, and commas in timestamps become dots.
pub fn srt_to_vtt(srt: &str) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for line in srt.trim_start_matches('\u{feff}').lines() {
        if line.contains("-->") {
            out.push_str(&line.replace(',', "."));
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

/// ASS/SSA → WebVTT: dialogue lines with styling codes removed.
pub fn ass_to_vtt(ass: &str) -> String {
    let mut out = String::from("WEBVTT\n\n");
    let mut text_index = 9;
    let stamp = |t: &str| -> Option<String> {
        let (h, rest) = t.trim().split_once(':')?;
        let (m, s) = rest.split_once(':')?;
        let (sec, cs) = s.split_once('.').unwrap_or((s, "0"));
        Some(format!("{:02}:{:02}:{:02}.{:03}", h.parse::<u32>().ok()?, m.parse::<u32>().ok()?, sec.parse::<u32>().ok()?, cs.parse::<u32>().ok()? * 10))
    };
    for line in ass.lines() {
        if let Some(f) = line.strip_prefix("Format:") {
            if let Some(i) = f.split(',').position(|c| c.trim() == "Text") {
                text_index = i;
            }
            continue;
        }
        let Some(d) = line.strip_prefix("Dialogue:") else { continue };
        let fields: Vec<&str> = d.splitn(text_index + 1, ',').collect();
        if fields.len() <= text_index {
            continue;
        }
        let (Some(start), Some(end)) = (stamp(fields[1]), stamp(fields[2])) else { continue };
        let mut text = String::new();
        let mut in_tag = false;
        for c in fields[text_index].chars() {
            match c {
                '{' => in_tag = true,
                '}' => in_tag = false,
                _ if !in_tag => text.push(c),
                _ => {}
            }
        }
        let text = text.replace("\\N", "\n").replace("\\n", "\n").replace("\\h", " ");
        out.push_str(&format!("{start} --> {end}\n{}\n\n", text.trim()));
    }
    out
}

async fn subtitle(user: AuthUser, State(state): State<AppState>, Path((id, key)): Path<(i64, String)>) -> ApiResult<Response> {
    user.require_scope("read")?;
    visible(&state, user.id, id).await?;
    let f = full(&state, id).await?;
    let path = library_file(&state, &f.root, &f.relative_path).await?;
    let key = key.trim_end_matches(".vtt");
    let vtt = if let Some(n) = key.strip_prefix('x').and_then(|n| n.parse::<usize>().ok()) {
        let p = path.clone();
        let (_, file) = tokio::task::spawn_blocking(move || sidecar_subs(&p)).await.map_err(|e| AppError::Internal(e.into()))?.into_iter().nth(n).ok_or(AppError::NotFound)?;
        let raw = tokio::fs::read(&file).await?;
        let text = String::from_utf8(raw.clone()).unwrap_or_else(|_| raw.iter().map(|b| *b as char).collect());
        let lower = file.to_string_lossy().to_lowercase();
        if lower.ends_with(".vtt") {
            text
        } else if lower.ends_with(".ass") || lower.ends_with(".ssa") {
            ass_to_vtt(&text)
        } else {
            srt_to_vtt(&text)
        }
    } else if let Some(n) = key.strip_prefix('e').and_then(|n| n.parse::<usize>().ok()) {
        let out = tokio::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
            .arg(&path)
            .args(["-map", &format!("0:s:{n}"), "-f", "webvtt", "pipe:1"])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|_| AppError::Unavailable("FFmpeg is needed for embedded subtitles".into()))?;
        if !out.status.success() {
            return Err(AppError::BadRequest("these subtitles could not be converted (picture subtitles are burned in instead)".into()));
        }
        String::from_utf8_lossy(&out.stdout).into_owned()
    } else {
        return Err(AppError::NotFound);
    };
    let mut r = Response::new(Body::from(vtt));
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/vtt; charset=utf-8"));
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=600"));
    Ok(r)
}

async fn trickplay(user: AuthUser, State(state): State<AppState>, Path((id, n)): Path<(i64, String)>, request: Request) -> ApiResult<Response> {
    user.require_scope("read")?;
    visible(&state, user.id, id).await?;
    let version: i64 = sqlx::query_scalar("SELECT trickplay FROM video_meta WHERE item_id = ?").bind(id).fetch_one(&state.db).await?;
    let n: u32 = n.trim_end_matches(".jpg").parse().map_err(|_| AppError::NotFound)?;
    if version == 0 || n == 0 || n > 999 {
        return Err(AppError::NotFound);
    }
    let file = crate::media::worker::trickplay_dir(&state.media.cache_dir, id, version).join(format!("{n:03}.jpg"));
    let mut r = files::serve_file(file, true, request).await?;
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=86400"));
    r.headers_mut().remove(header::CONTENT_DISPOSITION);
    Ok(r)
}

// ---------------------------------------------------------------------------
// HLS
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct HlsStart {
    #[serde(default)]
    audio: usize,
    #[serde(default)]
    height: u32,
    burn: Option<usize>,
}

async fn start_hls(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Json(b): Json<HlsStart>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let card = visible(&state, user.id, id).await?;
    if !matches!(b.height, 0 | 480 | 720 | 1080 | 1440 | 2160) || b.audio > 64 {
        return Err(AppError::BadRequest("unsupported quality".into()));
    }
    let duration = card.duration.filter(|d| *d > 0.0).ok_or_else(|| AppError::BadRequest("the video length is unknown; wait until the media engine has read it".into()))?;
    let f = full(&state, id).await?;
    let source = library_file(&state, &f.root, &f.relative_path).await?;
    let hw = if b.burn.is_some() {
        None
    } else {
        let pref = state.media.settings().hwaccel;
        state.media.hw.lock().await.as_ref().and_then(|r| r.pick(&pref))
    };
    let base = state.cfg.data_dir.join("hls");
    let session = state
        .media
        .hls
        .create(&base, user.id, source, duration, hls::Params { audio: b.audio, height: b.height, burn: b.burn }, hw)
        .map_err(|e| AppError::Internal(e.into()))?;
    Ok(Json(json!({ "session": session, "playlist": format!("/api/v1/media/movies/hls/{session}/index.m3u8"), "encoder": hw.map(|a| a.key()).unwrap_or("software") })))
}

async fn hls_playlist(user: AuthUser, State(state): State<AppState>, Path(session): Path<String>) -> ApiResult<Response> {
    let duration = state.media.hls.duration(&session, user.id).ok_or(AppError::NotFound)?;
    let mut r = Response::new(Body::from(hls::playlist(duration)));
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/vnd.apple.mpegurl"));
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(r)
}

async fn hls_segment(user: AuthUser, State(state): State<AppState>, Path((session, segment)): Path<(String, String)>, request: Request) -> ApiResult<Response> {
    let n: u64 = segment.trim_end_matches(".ts").parse().map_err(|_| AppError::NotFound)?;
    let file = state.media.hls.segment(&session, user.id, n, &state.media_transcode).await.map_err(AppError::Unavailable)?;
    let mut r = files::serve_file(file, true, request).await?;
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("video/mp2t"));
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=3600"));
    r.headers_mut().remove(header::CONTENT_DISPOSITION);
    r.headers_mut().remove(header::CONTENT_SECURITY_POLICY);
    Ok(r)
}

async fn hls_stop(user: AuthUser, State(state): State<AppState>, Path((session, _)): Path<(String, String)>) -> StatusCode {
    state.media.hls.stop(&session, user.id);
    StatusCode::NO_CONTENT
}

// ---------------------------------------------------------------------------
// Watch together
// ---------------------------------------------------------------------------

pub struct Room {
    pub item: i64,
    pub tx: broadcast::Sender<String>,
    pub members: usize,
}

#[derive(Default)]
pub struct Rooms(pub Mutex<HashMap<String, Room>>);

fn room_code() -> String {
    use rand_core::{OsRng, RngCore};
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut raw = [0u8; 6];
    OsRng.fill_bytes(&mut raw);
    raw.iter().map(|b| ALPHABET[*b as usize % ALPHABET.len()] as char).collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NewRoom {
    item_id: i64,
}

async fn create_room(user: AuthUser, State(state): State<AppState>, Json(b): Json<NewRoom>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    visible(&state, user.id, b.item_id).await?;
    let code = room_code();
    let (tx, _) = broadcast::channel(64);
    state.media.rooms.0.lock().unwrap_or_else(|e| e.into_inner()).insert(code.clone(), Room { item: b.item_id, tx, members: 0 });
    Ok(Json(json!({ "room": code, "itemId": b.item_id })))
}

/// `GET /together/{room}/item` — which video a room is watching (to join by code).
async fn room_item(user: AuthUser, State(state): State<AppState>, Path(room): Path<String>) -> ApiResult<Json<Value>> {
    let item = {
        let map = state.media.rooms.0.lock().unwrap_or_else(|e| e.into_inner());
        map.get(&room.to_uppercase()).or_else(|| map.get(&room)).map(|r| r.item).ok_or(AppError::NotFound)?
    };
    visible(&state, user.id, item).await?;
    Ok(Json(json!({ "itemId": item })))
}

/// Every member sends play, pause and seek events; the server relays them to
/// the others with the sender's name. Each member must be allowed to see the video.
async fn join_room(user: AuthUser, State(state): State<AppState>, Path(room): Path<String>, ws: WebSocketUpgrade) -> ApiResult<Response> {
    user.require_scope("read")?;
    let (item, tx) = {
        let map = state.media.rooms.0.lock().unwrap_or_else(|e| e.into_inner());
        let r = map.get(&room).ok_or(AppError::NotFound)?;
        (r.item, r.tx.clone())
    };
    visible(&state, user.id, item).await?;
    Ok(ws.on_upgrade(move |socket| async move {
        let (mut sink, mut stream) = socket.split();
        let mut rx = tx.subscribe();
        if let Some(r) = state.media.rooms.0.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&room) {
            r.members += 1;
        }
        // Each connection has its own id, so two devices on the same account
        // (phone and PC) still sync with each other.
        let conn = rand_core::RngCore::next_u64(&mut rand_core::OsRng);
        let _ = tx.send(json!({ "type": "joined", "from": user.username, "itemId": item, "conn": conn }).to_string());
        let mut forward = tokio::spawn(async move {
            while let Ok(msg) = rx.recv().await {
                // Do not echo a member's own events back.
                if serde_json::from_str::<Value>(&msg).ok().and_then(|v| v["conn"].as_u64()) == Some(conn) {
                    continue;
                }
                if sink.send(Message::Text(msg.into())).await.is_err() {
                    break;
                }
            }
        });
        let sender = tx.clone();
        let name = user.username.clone();
        let mut receive = tokio::spawn(async move {
            while let Some(Ok(Message::Text(text))) = stream.next().await {
                let Ok(mut v) = serde_json::from_str::<Value>(&text) else { continue };
                let kind = v["type"].as_str().unwrap_or_default();
                if !matches!(kind, "play" | "pause" | "seek" | "sync") || text.len() > 1024 {
                    continue;
                }
                v["from"] = json!(name);
                v["conn"] = json!(conn);
                let _ = sender.send(v.to_string());
            }
        });
        tokio::select! {
            _ = &mut forward => receive.abort(),
            _ = &mut receive => forward.abort(),
        }
        let _ = tx.send(json!({ "type": "left", "from": user.username, "conn": conn }).to_string());
        let mut map = state.media.rooms.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(r) = map.get_mut(&room) {
            r.members = r.members.saturating_sub(1);
            if r.members == 0 {
                map.remove(&room);
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtitle_conversion() {
        let vtt = srt_to_vtt("\u{feff}1\n00:00:01,500 --> 00:00:03,000\nHello\n");
        assert!(vtt.starts_with("WEBVTT\n\n1\n00:00:01.500 --> 00:00:03.000\nHello"));
        let ass = "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:02.50,0:00:04.00,Default,,0,0,0,,{\\i1}Hi,{\\i0} there\\Nfriend\n";
        let out = ass_to_vtt(ass);
        assert!(out.contains("00:00:02.500 --> 00:00:04.000\nHi, there\nfriend"), "{out}");
    }
}
