//! Feather Music: artists, albums, tracks, genres, home mixes, search, play
//! history, ratings, lyrics, artist radio, listening statistics, playlists
//! (with rules and M3U), internet radio stations and app passwords for
//! Subsonic-compatible players (see `subsonic`).
//!
//! A track is visible when its music library is yours or shared.

use std::collections::HashMap;

use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderValue, StatusCode, header},
    response::Response,
    routing::{get, post, put},
};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{FromRow, QueryBuilder, Sqlite};

use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    media::indexer,
    state::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/home", get(home))
        .route("/artists", get(artists))
        .route("/artists/{id}", get(artist))
        .route("/albums", get(albums))
        .route("/albums/{id}", get(album))
        .route("/tracks", get(tracks))
        .route("/tracks/{id}/lyrics", get(lyrics))
        .route("/tracks/{id}/rating", put(rate))
        .route("/genres", get(genres))
        .route("/search", get(search))
        .route("/plays", post(record_play))
        .route("/mix/artist/{id}", get(artist_mix))
        .route("/stats", get(stats))
        .route("/prefs", get(get_prefs).put(put_prefs))
        .route("/playlists", get(playlists).post(create_playlist))
        .route("/playlists/import", post(import_m3u))
        .route("/playlists/{id}", get(playlist).put(update_playlist).delete(delete_playlist))
        .route("/playlists/{id}/items", post(append_items))
        .route("/playlists/{id}/m3u", get(export_m3u))
        .route("/stations", get(stations).post(create_station))
        .route("/stations/{id}", axum::routing::delete(delete_station))
        .route("/app-passwords", get(app_passwords).post(create_app_password))
        .route("/app-passwords/{id}", axum::routing::delete(delete_app_password))
}

/// Visible, not binned music tracks. Bind the user id twice (state join, then access).
pub(crate) const TRACK_FROM: &str = "FROM media_items i JOIN media_libraries l ON l.id = i.library_id AND l.kind = 'music'
    JOIN media_audio a ON a.item_id = i.id
    LEFT JOIN music_artists ar ON ar.id = a.artist_id LEFT JOIN music_albums al ON al.id = a.album_id
    LEFT JOIN media_state s ON s.item_id = i.id AND s.user_id = ?";

pub(crate) fn push_access(sql: &mut QueryBuilder<'_, Sqlite>, user: i64) {
    sql.push(" WHERE i.trash_id IS NULL AND (l.owner_id = ").push_bind(user).push(" OR l.shared = 1)");
}

#[derive(Serialize, FromRow, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub id: i64,
    pub name: String,
    pub title: String,
    pub artist: String,
    pub album_artist: String,
    pub album: String,
    pub artist_id: Option<i64>,
    pub album_id: Option<i64>,
    pub track_no: Option<i64>,
    pub disc_no: Option<i64>,
    pub year: Option<i64>,
    pub genre: Option<String>,
    pub duration: Option<f64>,
    pub thumb: Option<i64>,
    pub favorite: bool,
    pub rating: Option<i64>,
    pub plays: i64,
    pub size: i64,
    pub bitrate: Option<i64>,
    pub sample_rate: Option<i64>,
    pub bit_depth: Option<i64>,
    pub channels: Option<i64>,
    pub track_gain: Option<f64>,
    pub album_gain: Option<f64>,
    pub added_at: Option<i64>,
    pub library_id: i64,
}

pub(crate) const TRACK_COLUMNS: &str = "SELECT i.id, i.name,
    COALESCE(a.title, i.name) AS title, COALESCE(a.artist, a.album_artist, 'Unknown artist') AS artist,
    COALESCE(ar.name, 'Unknown artist') AS album_artist, COALESCE(al.name, a.album, 'Unknown album') AS album,
    a.artist_id, a.album_id, a.track_no, a.disc_no, a.year, a.genre, i.duration, NULLIF(i.thumb_version, 0) AS thumb,
    COALESCE(s.favorite, 0) = 1 AS favorite, s.rating,
    (SELECT count(*) FROM music_plays p WHERE p.item_id = i.id AND p.user_id = s2.uid) AS plays,
    i.size, a.bitrate, a.sample_rate, a.bit_depth, a.channels, a.rg_track_gain AS track_gain, a.rg_album_gain AS album_gain,
    i.added_at, i.library_id ";

/// Starts a track query: columns, joins and access rules.
pub(crate) fn track_query<'a>(user: i64) -> QueryBuilder<'a, Sqlite> {
    let mut sql = QueryBuilder::<Sqlite>::new(TRACK_COLUMNS);
    sql.push(TRACK_FROM.replace("s.user_id = ?", "s.user_id = "));
    sql.push_bind(user);
    // `s2.uid` lets the play count subquery see the user without another bind per row.
    sql.push(" JOIN (SELECT ").push_bind(user).push(" AS uid) s2");
    push_access(&mut sql, user);
    sql
}

const ORDER_ALBUM: &str = " ORDER BY COALESCE(ar.name, '') COLLATE NOCASE, a.year, COALESCE(al.name, '') COLLATE NOCASE, a.disc_no, a.track_no, i.name COLLATE NOCASE";

#[derive(Deserialize, Default)]
pub struct TrackQuery {
    #[serde(default)]
    pub q: String,
    pub genre: Option<String>,
    pub artist: Option<i64>,
    pub album: Option<i64>,
    pub year: Option<i64>,
    /// Comma-separated track ids (Android Auto asks for songs by id).
    #[serde(default)]
    pub ids: Option<String>,
    #[serde(default)]
    pub favorite: bool,
    /// album (default), title, added, played, random, year
    pub sort: Option<String>,
    #[serde(default)]
    pub offset: i64,
    pub limit: Option<i64>,
}

fn search_words(q: &str) -> Option<String> {
    let words: Vec<String> = crate::media::worker::search_name(q).split_whitespace().take(8).map(|w| format!("\"{w}\"*")).collect();
    (!words.is_empty()).then(|| words.join(" "))
}

pub(crate) async fn find_tracks(state: &AppState, user: i64, q: &TrackQuery) -> ApiResult<Vec<Track>> {
    let limit = q.limit.unwrap_or(200);
    if !(1..=5000).contains(&limit) || !(0..=1_000_000).contains(&q.offset) || q.q.len() > 256 {
        return Err(AppError::BadRequest("invalid page or search".into()));
    }
    let mut sql = track_query(user);
    if let Some(g) = q.genre.as_deref().filter(|g| !g.is_empty()) {
        sql.push(" AND a.genre = ").push_bind(g.to_owned());
    }
    if let Some(ar) = q.artist {
        sql.push(" AND (a.artist_id = ").push_bind(ar).push(" OR lower(a.artist) = (SELECT lower(name) FROM music_artists WHERE id = ").push_bind(ar).push("))");
    }
    if let Some(ids) = q.ids.as_deref() {
        let ids: Vec<i64> = ids.split(',').filter_map(|x| x.trim().parse().ok()).take(200).collect();
        if !ids.is_empty() {
            sql.push(" AND i.id IN (");
            let mut sep = sql.separated(", ");
            for id in ids {
                sep.push_bind(id);
            }
            sql.push(")");
        }
    }
    if let Some(al) = q.album {
        sql.push(" AND a.album_id = ").push_bind(al);
    }
    if let Some(y) = q.year {
        sql.push(" AND a.year = ").push_bind(y);
    }
    if q.favorite {
        sql.push(" AND s.favorite = 1");
    }
    let text = q.q.trim();
    if !text.is_empty() {
        sql.push(" AND (instr(lower(i.name), lower(").push_bind(text.to_owned()).push(")) > 0");
        if let Some(words) = search_words(text) {
            sql.push(" OR i.id IN (SELECT rowid FROM media_search WHERE media_search MATCH ").push_bind(words).push(")");
        }
        sql.push(")");
    }
    sql.push(match q.sort.as_deref().unwrap_or("album") {
        "album" => ORDER_ALBUM,
        "title" => " ORDER BY COALESCE(a.title, i.name) COLLATE NOCASE",
        "added" => " ORDER BY i.added_at DESC, i.id DESC",
        "played" => " ORDER BY plays DESC, i.id",
        "random" => " ORDER BY random()",
        "year" => " ORDER BY a.year DESC, COALESCE(al.name, '') COLLATE NOCASE, a.disc_no, a.track_no",
        _ => return Err(AppError::BadRequest("unknown sort order".into())),
    });
    sql.push(" LIMIT ").push_bind(limit).push(" OFFSET ").push_bind(q.offset);
    Ok(sql.build_query_as().fetch_all(&state.db).await?)
}

async fn tracks(user: AuthUser, State(state): State<AppState>, Query(q): Query<TrackQuery>) -> ApiResult<Json<Vec<Track>>> {
    user.require_scope("read")?;
    Ok(Json(find_tracks(&state, user.id, &q).await?))
}

// ---------------------------------------------------------------------------
// Artists, albums and genres
// ---------------------------------------------------------------------------

#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ArtistRow {
    pub id: i64,
    pub name: String,
    pub album_count: i64,
    pub track_count: i64,
    pub cover_id: Option<i64>,
    #[sqlx(default)]
    pub cover_thumb: Option<i64>,
}

const ARTIST_SQL: &str = "SELECT ar.id, ar.name, count(DISTINCT a.album_id) AS album_count, count(*) AS track_count,
    max(CASE WHEN i.thumb_version > 0 THEN i.id END) AS cover_id
    FROM media_items i JOIN media_libraries l ON l.id = i.library_id AND l.kind = 'music'
    JOIN media_audio a ON a.item_id = i.id JOIN music_artists ar ON ar.id = a.artist_id";

#[derive(Deserialize)]
pub struct ListQuery {
    #[serde(default)]
    pub q: String,
    pub sort: Option<String>,
    pub genre: Option<String>,
    pub year: Option<i64>,
    #[serde(default)]
    pub offset: i64,
    pub limit: Option<i64>,
}

pub(crate) async fn find_artists(state: &AppState, user: i64, q: &ListQuery) -> ApiResult<Vec<ArtistRow>> {
    let limit = q.limit.unwrap_or(500).clamp(1, 5000);
    let mut sql = QueryBuilder::<Sqlite>::new(ARTIST_SQL);
    push_access(&mut sql, user);
    if !q.q.trim().is_empty() {
        sql.push(" AND instr(lower(ar.name), lower(").push_bind(q.q.trim().to_owned()).push(")) > 0");
    }
    if let Some(g) = q.genre.as_deref() {
        sql.push(" AND a.genre = ").push_bind(g.to_owned());
    }
    sql.push(" GROUP BY ar.id ORDER BY ar.name COLLATE NOCASE LIMIT ").push_bind(limit).push(" OFFSET ").push_bind(q.offset.max(0));
    let mut rows: Vec<ArtistRow> = sql.build_query_as().fetch_all(&state.db).await?;
    let versions = cover_versions(state, rows.iter().filter_map(|r| r.cover_id)).await?;
    for r in &mut rows {
        r.cover_thumb = r.cover_id.and_then(|c| versions.get(&c).copied());
    }
    Ok(rows)
}

async fn artists(user: AuthUser, State(state): State<AppState>, Query(q): Query<ListQuery>) -> ApiResult<Json<Vec<ArtistRow>>> {
    user.require_scope("read")?;
    Ok(Json(find_artists(&state, user.id, &q).await?))
}

#[derive(Serialize, FromRow, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AlbumRow {
    pub id: i64,
    pub name: String,
    pub artist: String,
    pub artist_id: i64,
    pub year: Option<i64>,
    pub genre: Option<String>,
    pub track_count: i64,
    pub duration: f64,
    pub cover_id: Option<i64>,
    #[sqlx(default)]
    pub cover_thumb: Option<i64>,
    pub added_at: Option<i64>,
    pub plays: i64,
}

pub(crate) async fn find_albums(state: &AppState, user: i64, q: &ListQuery, artist: Option<i64>, only: Option<i64>) -> ApiResult<Vec<AlbumRow>> {
    let limit = q.limit.unwrap_or(200).clamp(1, 5000);
    let mut sql = QueryBuilder::<Sqlite>::new(
        "SELECT al.id, al.name, ar.name AS artist, ar.id AS artist_id, max(a.year) AS year, max(a.genre) AS genre,
            count(*) AS track_count, COALESCE(sum(i.duration), 0.0) AS duration,
            max(CASE WHEN i.thumb_version > 0 THEN i.id END) AS cover_id,
            max(i.added_at) AS added_at,
            (SELECT count(*) FROM music_plays p JOIN media_audio pa ON pa.item_id = p.item_id WHERE pa.album_id = al.id AND p.user_id = ",
    );
    sql.push_bind(user).push(") AS plays FROM media_items i JOIN media_libraries l ON l.id = i.library_id AND l.kind = 'music'
        JOIN media_audio a ON a.item_id = i.id JOIN music_albums al ON al.id = a.album_id JOIN music_artists ar ON ar.id = al.artist_id");
    push_access(&mut sql, user);
    if let Some(ar) = artist {
        sql.push(" AND al.artist_id = ").push_bind(ar);
    }
    if let Some(id) = only {
        sql.push(" AND al.id = ").push_bind(id);
    }
    if !q.q.trim().is_empty() {
        sql.push(" AND (instr(lower(al.name), lower(").push_bind(q.q.trim().to_owned()).push(")) > 0 OR instr(lower(ar.name), lower(").push_bind(q.q.trim().to_owned()).push(")) > 0)");
    }
    if let Some(g) = q.genre.as_deref() {
        sql.push(" AND a.genre = ").push_bind(g.to_owned());
    }
    if let Some(y) = q.year {
        sql.push(" AND a.year = ").push_bind(y);
    }
    sql.push(" GROUP BY al.id");
    sql.push(match q.sort.as_deref().unwrap_or("name") {
        "name" => " ORDER BY al.name COLLATE NOCASE",
        "artist" => " ORDER BY ar.name COLLATE NOCASE, year",
        "year" => " ORDER BY year DESC, al.name COLLATE NOCASE",
        "recent" => " ORDER BY added_at DESC",
        "played" => " ORDER BY plays DESC, al.name",
        "random" => " ORDER BY random()",
        _ => return Err(AppError::BadRequest("unknown sort order".into())),
    });
    sql.push(" LIMIT ").push_bind(limit).push(" OFFSET ").push_bind(q.offset.max(0));
    let mut rows: Vec<AlbumRow> = sql.build_query_as().fetch_all(&state.db).await?;
    let versions = cover_versions(state, rows.iter().filter_map(|r| r.cover_id)).await?;
    for r in &mut rows {
        r.cover_thumb = r.cover_id.and_then(|c| versions.get(&c).copied());
    }
    Ok(rows)
}

/// Current thumbnail versions for cover items.
async fn cover_versions(state: &AppState, ids: impl Iterator<Item = i64>) -> ApiResult<HashMap<i64, i64>> {
    let ids: Vec<i64> = ids.collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let mut sql = QueryBuilder::<Sqlite>::new("SELECT id, thumb_version FROM media_items WHERE thumb_version > 0 AND id IN (");
    let mut sep = sql.separated(", ");
    for id in &ids {
        sep.push_bind(*id);
    }
    sql.push(")");
    Ok(sql.build_query_as::<(i64, i64)>().fetch_all(&state.db).await?.into_iter().collect())
}

async fn albums(user: AuthUser, State(state): State<AppState>, Query(q): Query<ListQuery>) -> ApiResult<Json<Vec<AlbumRow>>> {
    user.require_scope("read")?;
    Ok(Json(find_albums(&state, user.id, &q, None, None).await?))
}

fn empty_list() -> ListQuery {
    ListQuery { q: String::new(), sort: None, genre: None, year: None, offset: 0, limit: None }
}

async fn album(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let row = find_albums(&state, user.id, &empty_list(), None, Some(id)).await?.into_iter().next().ok_or(AppError::NotFound)?;
    let tracks = find_tracks(&state, user.id, &TrackQuery { album: Some(id), limit: Some(2000), ..TrackQuery::default() }).await?;
    Ok(Json(json!({ "album": row, "tracks": tracks })))
}

async fn artist(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let name: String = sqlx::query_scalar("SELECT name FROM music_artists WHERE id = ?").bind(id).fetch_optional(&state.db).await?.ok_or(AppError::NotFound)?;
    let mut list = empty_list();
    list.sort = Some("year".into());
    let albums = find_albums(&state, user.id, &list, Some(id), None).await?;
    let top = find_tracks(&state, user.id, &TrackQuery { artist: Some(id), sort: Some("played".into()), limit: Some(10), ..TrackQuery::default() }).await?;
    if albums.is_empty() && top.is_empty() {
        return Err(AppError::NotFound);
    }
    // Related: artists sharing this artist's genres, by how much they overlap.
    let related: Vec<(i64, String, i64)> = sqlx::query_as(
        "SELECT ar.id, ar.name, count(*) AS n FROM media_audio a JOIN music_artists ar ON ar.id = a.artist_id
         JOIN media_items i ON i.id = a.item_id JOIN media_libraries l ON l.id = i.library_id
         WHERE a.genre IN (SELECT DISTINCT genre FROM media_audio WHERE artist_id = ? AND genre IS NOT NULL)
           AND ar.id <> ? AND i.trash_id IS NULL AND (l.owner_id = ? OR l.shared = 1)
         GROUP BY ar.id ORDER BY n DESC LIMIT 12",
    )
    .bind(id)
    .bind(id)
    .bind(user.id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!({
        "artist": { "id": id, "name": name },
        "albums": albums,
        "topTracks": top,
        "related": related.into_iter().map(|(id, name, _)| json!({"id": id, "name": name})).collect::<Vec<_>>(),
    })))
}

#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct GenreRow {
    pub name: String,
    pub track_count: i64,
    pub album_count: i64,
}

pub(crate) async fn find_genres(state: &AppState, user: i64) -> ApiResult<Vec<GenreRow>> {
    let mut sql = QueryBuilder::<Sqlite>::new(
        "SELECT a.genre AS name, count(*) AS track_count, count(DISTINCT a.album_id) AS album_count
         FROM media_items i JOIN media_libraries l ON l.id = i.library_id AND l.kind = 'music' JOIN media_audio a ON a.item_id = i.id",
    );
    push_access(&mut sql, user);
    sql.push(" AND a.genre IS NOT NULL AND a.genre <> '' GROUP BY a.genre ORDER BY track_count DESC");
    Ok(sql.build_query_as().fetch_all(&state.db).await?)
}

async fn genres(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Vec<GenreRow>>> {
    user.require_scope("read")?;
    Ok(Json(find_genres(&state, user.id).await?))
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
}

async fn search(user: AuthUser, State(state): State<AppState>, Query(q): Query<SearchQuery>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let mut list = empty_list();
    list.q = q.q.clone();
    list.limit = Some(12);
    let artists = find_artists(&state, user.id, &list).await?;
    let albums = find_albums(&state, user.id, &list, None, None).await?;
    let tracks = find_tracks(&state, user.id, &TrackQuery { q: q.q, limit: Some(50), sort: Some("title".into()), ..TrackQuery::default() }).await?;
    Ok(Json(json!({ "artists": artists, "albums": albums, "tracks": tracks })))
}

// ---------------------------------------------------------------------------
// Home, plays, ratings, lyrics, mixes and statistics
// ---------------------------------------------------------------------------

async fn home(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let mut recent = empty_list();
    recent.sort = Some("recent".into());
    recent.limit = Some(18);
    let recent_albums = find_albums(&state, user.id, &recent, None, None).await?;
    let most_played = find_tracks(&state, user.id, &TrackQuery { sort: Some("played".into()), limit: Some(30), ..TrackQuery::default() }).await?.into_iter().filter(|t| t.plays > 0).take(12).collect::<Vec<_>>();
    // Favourites not played for 90 days (or never).
    let mut sql = track_query(user.id);
    sql.push(" AND s.favorite = 1 AND COALESCE((SELECT max(played_at) FROM music_plays p WHERE p.item_id = i.id AND p.user_id = ")
        .push_bind(user.id)
        .push("), 0) < ")
        .push_bind(db::now() - 90 * 86_400)
        .push(" ORDER BY random() LIMIT 12");
    let forgotten: Vec<Track> = sql.build_query_as().fetch_all(&state.db).await?;
    // What you played on this day in earlier years.
    let mut sql = track_query(user.id);
    sql.push(" AND i.id IN (SELECT item_id FROM music_plays WHERE user_id = ")
        .push_bind(user.id)
        .push(" AND strftime('%m-%d', played_at, 'unixepoch') = strftime('%m-%d', 'now') AND played_at < ")
        .push_bind(db::now() - 300 * 86_400)
        .push(") LIMIT 12");
    let on_this_day: Vec<Track> = sql.build_query_as().fetch_all(&state.db).await?;
    let mut sql = track_query(user.id);
    sql.push(" AND i.id IN (SELECT item_id FROM music_plays WHERE user_id = ")
        .push_bind(user.id)
        .push(" ORDER BY played_at DESC LIMIT 200) ORDER BY (SELECT max(played_at) FROM music_plays p WHERE p.item_id = i.id AND p.user_id = ")
        .push_bind(user.id)
        .push(") DESC LIMIT 12");
    let recently_played: Vec<Track> = sql.build_query_as().fetch_all(&state.db).await?;
    let genres = find_genres(&state, user.id).await?.into_iter().take(12).collect::<Vec<_>>();
    let counts: (i64, i64, i64) = {
        let mut sql = QueryBuilder::<Sqlite>::new(
            "SELECT count(*), count(DISTINCT a.album_id), count(DISTINCT a.artist_id) FROM media_items i JOIN media_libraries l ON l.id = i.library_id AND l.kind = 'music' JOIN media_audio a ON a.item_id = i.id",
        );
        push_access(&mut sql, user.id);
        sql.build_query_as().fetch_one(&state.db).await?
    };
    Ok(Json(json!({
        "recentAlbums": recent_albums, "mostPlayed": most_played, "forgotten": forgotten, "onThisDay": on_this_day,
        "recentlyPlayed": recently_played, "genres": genres,
        "counts": { "tracks": counts.0, "albums": counts.1, "artists": counts.2 },
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Play {
    item_id: i64,
    seconds: f64,
}

async fn can_play(state: &AppState, user: i64, id: i64) -> ApiResult<()> {
    let mut sql = QueryBuilder::<Sqlite>::new("SELECT i.id FROM media_items i JOIN media_libraries l ON l.id = i.library_id AND l.kind = 'music'");
    push_access(&mut sql, user);
    sql.push(" AND i.id = ").push_bind(id);
    sql.build_query_scalar::<i64>().fetch_optional(&state.db).await?.ok_or(AppError::NotFound)?;
    Ok(())
}

/// Records a play (sent by the player after 30 seconds or half the track).
pub(crate) async fn add_play(state: &AppState, user: i64, item: i64, seconds: f64, at: i64) -> ApiResult<()> {
    if !seconds.is_finite() || !(0.0..=86_400.0).contains(&seconds) {
        return Err(AppError::BadRequest("invalid listening time".into()));
    }
    can_play(state, user, item).await?;
    // One play per track per minute, so retries do not double count.
    let recent: Option<i64> = sqlx::query_scalar("SELECT id FROM music_plays WHERE user_id = ? AND item_id = ? AND played_at > ?").bind(user).bind(item).bind(at - 60).fetch_optional(&state.db).await?;
    if recent.is_none() {
        sqlx::query("INSERT INTO music_plays (user_id, item_id, played_at, seconds) VALUES (?, ?, ?, ?)").bind(user).bind(item).bind(at).bind(seconds).execute(&state.db).await?;
    }
    Ok(())
}

async fn record_play(user: AuthUser, State(state): State<AppState>, Json(p): Json<Play>) -> ApiResult<StatusCode> {
    user.require_scope("read")?;
    add_play(&state, user.id, p.item_id, p.seconds, db::now()).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Rating {
    rating: i64,
}

pub(crate) async fn set_rating(state: &AppState, user: i64, id: i64, rating: i64) -> ApiResult<()> {
    if !(0..=5).contains(&rating) {
        return Err(AppError::BadRequest("rating must be 0 to 5".into()));
    }
    can_play(state, user, id).await?;
    sqlx::query(
        "INSERT INTO media_state (user_id, item_id, rating) VALUES (?, ?, NULLIF(?, 0))
         ON CONFLICT (user_id, item_id) DO UPDATE SET rating = excluded.rating",
    )
    .bind(user)
    .bind(id)
    .bind(rating)
    .execute(&state.db)
    .await?;
    Ok(())
}

async fn rate(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Json(r): Json<Rating>) -> ApiResult<StatusCode> {
    user.require_scope("read")?;
    set_rating(&state, user.id, id, r.rating).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, Debug, PartialEq)]
pub struct LyricLine {
    /// Seconds from the start.
    pub time: f64,
    pub text: String,
}

/// Parses `[mm:ss.xx]` LRC lines; lines with several stamps repeat.
pub fn parse_lrc(text: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut rest = line.trim();
        let mut times = Vec::new();
        while let Some(stripped) = rest.strip_prefix('[') {
            let Some(end) = stripped.find(']') else { break };
            let stamp = &stripped[..end];
            if let Some((m, s)) = stamp.split_once(':')
                && let (Ok(m), Ok(s)) = (m.parse::<f64>(), s.parse::<f64>())
            {
                times.push(m * 60.0 + s);
            }
            rest = &stripped[end + 1..];
        }
        for t in times {
            out.push(LyricLine { time: t, text: rest.trim().to_owned() });
        }
    }
    out.sort_by(|a, b| a.time.total_cmp(&b.time));
    out
}

pub(crate) async fn lyrics_for(state: &AppState, user: i64, id: i64) -> ApiResult<Value> {
    can_play(state, user, id).await?;
    let (root, rel, tag): (String, String, Option<String>) = sqlx::query_as(
        "SELECT l.path, i.relative_path, a.lyrics FROM media_items i JOIN media_libraries l ON l.id = i.library_id JOIN media_audio a ON a.item_id = i.id WHERE i.id = ?",
    )
    .bind(id)
    .fetch_one(&state.db)
    .await?;
    // A sidecar .lrc next to the track wins; otherwise the tag.
    let virtual_path = format!("{}/{rel}", root.trim_end_matches('/'));
    let resolver = state.clone();
    let sidecar = tokio::task::spawn_blocking(move || {
        let path = indexer::resolve_visible(&resolver, &virtual_path).ok()?;
        let lrc = path.with_extension("lrc");
        let meta = std::fs::symlink_metadata(&lrc).ok()?;
        (meta.is_file() && meta.len() <= 512 * 1024).then(|| std::fs::read_to_string(lrc).ok()).flatten()
    })
    .await
    .ok()
    .flatten();
    let text = sidecar.or(tag);
    let Some(text) = text else { return Ok(json!({ "synced": null, "plain": null })) };
    let synced = parse_lrc(&text);
    if synced.is_empty() {
        Ok(json!({ "synced": null, "plain": text }))
    } else {
        let plain = synced.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
        Ok(json!({ "synced": synced, "plain": plain }))
    }
}

async fn lyrics(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    Ok(Json(lyrics_for(&state, user.id, id).await?))
}

/// "Artist radio": this artist's tracks mixed with artists sharing their
/// genres and era. No listening data leaves the server.
pub(crate) async fn mix_for(state: &AppState, user: i64, artist: i64, size: i64) -> ApiResult<Vec<Track>> {
    let (genres, years): (Option<String>, Option<f64>) = sqlx::query_as("SELECT group_concat(DISTINCT genre), avg(year) FROM media_audio WHERE artist_id = ?").bind(artist).fetch_one(&state.db).await?;
    let own = find_tracks(state, user, &TrackQuery { artist: Some(artist), sort: Some("random".into()), limit: Some(size / 3 + 1), ..TrackQuery::default() }).await?;
    let mut sql = track_query(user);
    sql.push(" AND COALESCE(a.artist_id, 0) <> ").push_bind(artist);
    let genre_list: Vec<String> = genres.unwrap_or_default().split(',').map(str::to_owned).filter(|g| !g.is_empty()).collect();
    if !genre_list.is_empty() {
        sql.push(" AND a.genre IN (");
        let mut sep = sql.separated(", ");
        for g in &genre_list {
            sep.push_bind(g.clone());
        }
        sql.push(")");
    }
    if let Some(y) = years {
        sql.push(" AND (a.year IS NULL OR abs(a.year - ").push_bind(y).push(") <= 12)");
    }
    sql.push(" ORDER BY random() LIMIT ").push_bind(size);
    let others: Vec<Track> = sql.build_query_as().fetch_all(&state.db).await?;
    // Interleave: roughly one of the artist's own tracks every third song.
    let mut out = Vec::new();
    let (mut a, mut b) = (own.into_iter(), others.into_iter());
    loop {
        let x = a.next();
        let y1 = b.next();
        let y2 = b.next();
        if x.is_none() && y1.is_none() {
            break;
        }
        out.extend(x);
        out.extend(y1);
        out.extend(y2);
        if out.len() as i64 >= size {
            break;
        }
    }
    out.truncate(size as usize);
    Ok(out)
}

async fn artist_mix(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Vec<Track>>> {
    user.require_scope("read")?;
    Ok(Json(mix_for(&state, user.id, id, 60).await?))
}

#[derive(Deserialize)]
struct StatsQuery {
    days: Option<i64>,
}

async fn stats(user: AuthUser, State(state): State<AppState>, Query(q): Query<StatsQuery>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let days = q.days.unwrap_or(30).clamp(1, 3650);
    let since = db::now() - days * 86_400;
    let (plays, seconds): (i64, f64) = sqlx::query_as("SELECT count(*), COALESCE(sum(seconds), 0.0) FROM music_plays WHERE user_id = ? AND played_at >= ?").bind(user.id).bind(since).fetch_one(&state.db).await?;
    let top = |sql: &'static str| {
        let state = state.clone();
        async move {
            sqlx::query_as::<_, (i64, String, i64, f64)>(sql).bind(user.id).bind(since).fetch_all(&state.db).await
        }
    };
    let artists = top(
        "SELECT ar.id, ar.name, count(*), COALESCE(sum(p.seconds), 0.0) FROM music_plays p JOIN media_audio a ON a.item_id = p.item_id JOIN music_artists ar ON ar.id = a.artist_id
         WHERE p.user_id = ? AND p.played_at >= ? GROUP BY ar.id ORDER BY count(*) DESC LIMIT 10",
    )
    .await?;
    let albums = top(
        "SELECT al.id, al.name, count(*), COALESCE(sum(p.seconds), 0.0) FROM music_plays p JOIN media_audio a ON a.item_id = p.item_id JOIN music_albums al ON al.id = a.album_id
         WHERE p.user_id = ? AND p.played_at >= ? GROUP BY al.id ORDER BY count(*) DESC LIMIT 10",
    )
    .await?;
    let tracks = top(
        "SELECT i.id, COALESCE(a.title, i.name), count(*), COALESCE(sum(p.seconds), 0.0) FROM music_plays p JOIN media_items i ON i.id = p.item_id JOIN media_audio a ON a.item_id = i.id
         WHERE p.user_id = ? AND p.played_at >= ? GROUP BY i.id ORDER BY count(*) DESC LIMIT 10",
    )
    .await?;
    let by_day: Vec<(String, i64, f64)> = sqlx::query_as(
        "SELECT strftime('%Y-%m-%d', played_at, 'unixepoch') AS d, count(*), COALESCE(sum(seconds), 0.0) FROM music_plays
         WHERE user_id = ? AND played_at >= ? GROUP BY d ORDER BY d",
    )
    .bind(user.id)
    .bind(since)
    .fetch_all(&state.db)
    .await?;
    let rows = |v: Vec<(i64, String, i64, f64)>| v.into_iter().map(|(id, name, plays, secs)| json!({"id": id, "name": name, "plays": plays, "seconds": secs})).collect::<Vec<_>>();
    Ok(Json(json!({
        "days": days, "plays": plays, "seconds": seconds,
        "topArtists": rows(artists), "topAlbums": rows(albums), "topTracks": rows(tracks),
        "byDay": by_day.into_iter().map(|(d, n, s)| json!({"day": d, "plays": n, "seconds": s})).collect::<Vec<_>>(),
    })))
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Prefs {
    /// `off`, `track` or `album`.
    pub replay_gain: String,
    /// Seconds of crossfade between tracks (0–12). 0 plays gaplessly.
    pub crossfade: f64,
}

impl Default for Prefs {
    fn default() -> Self {
        Self { replay_gain: "album".into(), crossfade: 0.0 }
    }
}

fn prefs_key(user: i64) -> String {
    format!("music_prefs:{user}")
}

async fn get_prefs(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Prefs>> {
    user.require_scope("read")?;
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(prefs_key(user.id)).fetch_optional(&state.db).await?;
    Ok(Json(raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default()))
}

async fn put_prefs(user: AuthUser, State(state): State<AppState>, Json(p): Json<Prefs>) -> ApiResult<Json<Prefs>> {
    user.require_scope("read")?;
    if !matches!(p.replay_gain.as_str(), "off" | "track" | "album") || !(0.0..=12.0).contains(&p.crossfade) {
        return Err(AppError::BadRequest("volume levelling must be off, track or album, and crossfade 0 to 12 seconds".into()));
    }
    sqlx::query("INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value")
        .bind(prefs_key(user.id))
        .bind(serde_json::to_string(&p).unwrap_or_default())
        .execute(&state.db)
        .await?;
    Ok(Json(p))
}

// ---------------------------------------------------------------------------
// Playlists
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    #[serde(rename = "match")]
    pub r#match: String,
    pub rules: Vec<Rule>,
    /// `random`, `played`, `added`, `album`, `title`
    pub sort: Option<String>,
    pub limit: Option<i64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    /// genre, artist, album, yearFrom, yearTo, rating, favorite, playsAtLeast,
    /// playsAtMost, notPlayedDays, addedDays, title
    pub field: String,
    pub value: Value,
}

fn push_rule(sql: &mut QueryBuilder<'_, Sqlite>, rule: &Rule, user: i64) -> ApiResult<()> {
    let text = || rule.value.as_str().map(str::trim).filter(|s| !s.is_empty() && s.len() <= 120).map(str::to_owned).ok_or_else(|| AppError::BadRequest(format!("rule {} needs text", rule.field)));
    let number = || rule.value.as_i64().ok_or_else(|| AppError::BadRequest(format!("rule {} needs a number", rule.field)));
    let plays = |sql: &mut QueryBuilder<'_, Sqlite>| {
        sql.push("(SELECT count(*) FROM music_plays p WHERE p.item_id = i.id AND p.user_id = ").push_bind(user).push(")");
    };
    match rule.field.as_str() {
        "genre" => {
            sql.push("a.genre = ").push_bind(text()?);
        }
        "artist" => {
            sql.push("(instr(lower(COALESCE(a.artist, '')), lower(").push_bind(text()?).push(")) > 0 OR instr(lower(COALESCE(ar.name, '')), lower(").push_bind(text()?).push(")) > 0)");
        }
        "album" => {
            sql.push("instr(lower(COALESCE(al.name, '')), lower(").push_bind(text()?).push(")) > 0");
        }
        "title" => {
            sql.push("instr(lower(COALESCE(a.title, i.name)), lower(").push_bind(text()?).push(")) > 0");
        }
        "yearFrom" => {
            sql.push("a.year >= ").push_bind(number()?);
        }
        "yearTo" => {
            sql.push("a.year <= ").push_bind(number()?);
        }
        "rating" => {
            sql.push("COALESCE(s.rating, 0) >= ").push_bind(number()?);
        }
        "favorite" => {
            sql.push(if rule.value.as_bool().unwrap_or(true) { "COALESCE(s.favorite, 0) = 1" } else { "COALESCE(s.favorite, 0) = 0" });
        }
        "playsAtLeast" => {
            plays(sql);
            sql.push(" >= ").push_bind(number()?);
        }
        "playsAtMost" => {
            plays(sql);
            sql.push(" <= ").push_bind(number()?);
        }
        "notPlayedDays" => {
            sql.push("COALESCE((SELECT max(played_at) FROM music_plays p WHERE p.item_id = i.id AND p.user_id = ")
                .push_bind(user)
                .push("), 0) < ")
                .push_bind(db::now() - number()?.clamp(1, 36_500) * 86_400);
        }
        "addedDays" => {
            sql.push("i.added_at >= ").push_bind(db::now() - number()?.clamp(1, 36_500) * 86_400);
        }
        other => return Err(AppError::BadRequest(format!("unknown rule {other}"))),
    }
    Ok(())
}

fn validate_rules(r: &Rules) -> ApiResult<()> {
    if !matches!(r.r#match.as_str(), "all" | "any") || r.rules.is_empty() || r.rules.len() > 12 || r.limit.is_some_and(|l| !(1..=5000).contains(&l)) {
        return Err(AppError::BadRequest("a smart playlist needs 1 to 12 rules, match all or any, and at most 5,000 songs".into()));
    }
    if r.sort.as_deref().is_some_and(|s| !matches!(s, "random" | "played" | "added" | "album" | "title")) {
        return Err(AppError::BadRequest("unknown sort order".into()));
    }
    let mut probe = QueryBuilder::<Sqlite>::new("");
    for rule in &r.rules {
        push_rule(&mut probe, rule, 0)?;
    }
    Ok(())
}

#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistRow {
    pub id: i64,
    pub owner_id: i64,
    pub owner_name: String,
    pub name: String,
    pub description: String,
    pub smart: bool,
    pub shared: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub track_count: i64,
}

const PLAYLIST_SQL: &str = "SELECT p.id, p.owner_id, u.username AS owner_name, p.name, p.description, p.rules IS NOT NULL AS smart, p.shared,
    p.created_at, p.updated_at, (SELECT count(*) FROM music_playlist_items WHERE playlist_id = p.id) AS track_count
    FROM music_playlists p JOIN users u ON u.id = p.owner_id";

pub(crate) async fn list_playlists(state: &AppState, user: i64) -> ApiResult<Vec<PlaylistRow>> {
    Ok(sqlx::query_as(&format!("{PLAYLIST_SQL} WHERE p.owner_id = ? OR p.shared = 1 ORDER BY p.updated_at DESC")).bind(user).fetch_all(&state.db).await?)
}

async fn playlists(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Vec<PlaylistRow>>> {
    user.require_scope("read")?;
    Ok(Json(list_playlists(&state, user.id).await?))
}

pub(crate) async fn playlist_row(state: &AppState, user: i64, id: i64) -> ApiResult<(PlaylistRow, Option<Rules>)> {
    let row: PlaylistRow = sqlx::query_as(&format!("{PLAYLIST_SQL} WHERE p.id = ? AND (p.owner_id = ? OR p.shared = 1)")).bind(id).bind(user).fetch_optional(&state.db).await?.ok_or(AppError::NotFound)?;
    let rules: Option<String> = sqlx::query_scalar("SELECT rules FROM music_playlists WHERE id = ?").bind(id).fetch_one(&state.db).await?;
    Ok((row, rules.and_then(|r| serde_json::from_str(&r).ok())))
}

/// Tracks of a playlist as the viewer sees them (rules run with their own plays and ratings).
pub(crate) async fn playlist_tracks(state: &AppState, user: i64, id: i64, rules: Option<&Rules>) -> ApiResult<Vec<Track>> {
    let mut sql = track_query(user);
    if let Some(r) = rules {
        sql.push(" AND (");
        for (n, rule) in r.rules.iter().enumerate() {
            if n > 0 {
                sql.push(if r.r#match == "any" { " OR " } else { " AND " });
            }
            sql.push("(");
            push_rule(&mut sql, rule, user)?;
            sql.push(")");
        }
        sql.push(")");
        sql.push(match r.sort.as_deref().unwrap_or("album") {
            "random" => " ORDER BY random()",
            "played" => " ORDER BY plays DESC",
            "added" => " ORDER BY i.added_at DESC",
            "title" => " ORDER BY COALESCE(a.title, i.name) COLLATE NOCASE",
            _ => ORDER_ALBUM,
        });
        sql.push(" LIMIT ").push_bind(r.limit.unwrap_or(500));
    } else {
        sql.push(" AND i.id IN (SELECT item_id FROM music_playlist_items WHERE playlist_id = ").push_bind(id).push(")");
        sql.push(" ORDER BY (SELECT min(position) FROM music_playlist_items WHERE playlist_id = ").push_bind(id).push(" AND item_id = i.id)");
    }
    Ok(sql.build_query_as().fetch_all(&state.db).await?)
}

async fn playlist(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let (row, rules) = playlist_row(&state, user.id, id).await?;
    let tracks = playlist_tracks(&state, user.id, id, rules.as_ref()).await?;
    Ok(Json(json!({ "playlist": row, "rules": rules, "tracks": tracks })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlaylistInput {
    pub name: Option<String>,
    pub description: Option<String>,
    pub rules: Option<Rules>,
    pub shared: Option<bool>,
    /// For a normal playlist: the full list, in order (replaces the old one).
    pub item_ids: Option<Vec<i64>>,
}

fn playlist_name(n: &str) -> ApiResult<String> {
    let n = n.trim();
    if n.is_empty() || n.chars().count() > 100 || n.chars().any(char::is_control) {
        return Err(AppError::BadRequest("playlist names need 1 to 100 visible characters".into()));
    }
    Ok(n.to_owned())
}

pub(crate) async fn set_items(state: &AppState, user: i64, id: i64, ids: &[i64]) -> ApiResult<()> {
    if ids.len() > 5000 {
        return Err(AppError::BadRequest("playlists hold at most 5,000 songs".into()));
    }
    for item in ids {
        can_play(state, user, *item).await?;
    }
    let mut tx = state.db.begin().await?;
    sqlx::query("DELETE FROM music_playlist_items WHERE playlist_id = ?").bind(id).execute(&mut *tx).await?;
    for (n, item) in ids.iter().enumerate() {
        sqlx::query("INSERT INTO music_playlist_items (playlist_id, item_id, position) VALUES (?, ?, ?)").bind(id).bind(item).bind(n as i64).execute(&mut *tx).await?;
    }
    sqlx::query("UPDATE music_playlists SET updated_at = ? WHERE id = ?").bind(db::now()).bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

pub(crate) async fn new_playlist(state: &AppState, user: &AuthUser, input: &PlaylistInput) -> ApiResult<i64> {
    let name = playlist_name(input.name.as_deref().unwrap_or_default())?;
    if let Some(r) = &input.rules {
        validate_rules(r)?;
    }
    let shared = input.shared.unwrap_or(false);
    let now = db::now();
    let id: i64 = sqlx::query_scalar("INSERT INTO music_playlists (owner_id, name, description, rules, shared, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id")
        .bind(user.id)
        .bind(&name)
        .bind(input.description.as_deref().unwrap_or_default().trim())
        .bind(input.rules.as_ref().map(|r| serde_json::to_string(r).unwrap_or_default()))
        .bind(shared)
        .bind(now)
        .bind(now)
        .fetch_one(&state.db)
        .await?;
    if input.rules.is_none()
        && let Some(ids) = &input.item_ids
    {
        set_items(state, user.id, id, ids).await?;
    }
    Ok(id)
}

async fn create_playlist(user: AuthUser, State(state): State<AppState>, Json(input): Json<PlaylistInput>) -> ApiResult<(StatusCode, Json<Value>)> {
    user.require_scope("read")?;
    let id = new_playlist(&state, &user, &input).await?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

async fn owned(state: &AppState, user: i64, id: i64) -> ApiResult<bool> {
    let owner: i64 = sqlx::query_scalar("SELECT owner_id FROM music_playlists WHERE id = ? AND (owner_id = ? OR shared = 1)").bind(id).bind(user).fetch_optional(&state.db).await?.ok_or(AppError::NotFound)?;
    if owner != user {
        return Err(AppError::Forbidden("only the owner can change this playlist".into()));
    }
    let smart: bool = sqlx::query_scalar("SELECT rules IS NOT NULL FROM music_playlists WHERE id = ?").bind(id).fetch_one(&state.db).await?;
    Ok(smart)
}

pub(crate) async fn change_playlist(state: &AppState, user: i64, id: i64, input: &PlaylistInput) -> ApiResult<()> {
    let smart = owned(state, user, id).await?;
    if let Some(n) = &input.name {
        sqlx::query("UPDATE music_playlists SET name = ? WHERE id = ?").bind(playlist_name(n)?).bind(id).execute(&state.db).await?;
    }
    if let Some(d) = &input.description {
        if d.chars().count() > 2000 {
            return Err(AppError::BadRequest("descriptions can be at most 2,000 characters".into()));
        }
        sqlx::query("UPDATE music_playlists SET description = ? WHERE id = ?").bind(d.trim()).bind(id).execute(&state.db).await?;
    }
    if let Some(s) = input.shared {
        sqlx::query("UPDATE music_playlists SET shared = ? WHERE id = ?").bind(s).bind(id).execute(&state.db).await?;
    }
    if let Some(r) = &input.rules {
        if !smart {
            return Err(AppError::BadRequest("only smart playlists have rules".into()));
        }
        validate_rules(r)?;
        sqlx::query("UPDATE music_playlists SET rules = ? WHERE id = ?").bind(serde_json::to_string(r).unwrap_or_default()).bind(id).execute(&state.db).await?;
    }
    if let Some(ids) = &input.item_ids {
        if smart {
            return Err(AppError::BadRequest("smart playlists fill themselves from their rules".into()));
        }
        set_items(state, user, id, ids).await?;
    }
    sqlx::query("UPDATE music_playlists SET updated_at = ? WHERE id = ?").bind(db::now()).bind(id).execute(&state.db).await?;
    Ok(())
}

async fn update_playlist(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Json(input): Json<PlaylistInput>) -> ApiResult<StatusCode> {
    user.require_scope("read")?;
    change_playlist(&state, user.id, id, &input).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn remove_playlist(state: &AppState, user: i64, id: i64) -> ApiResult<()> {
    owned(state, user, id).await?;
    sqlx::query("DELETE FROM music_playlists WHERE id = ?").bind(id).execute(&state.db).await?;
    Ok(())
}

async fn delete_playlist(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<StatusCode> {
    user.require_scope("read")?;
    remove_playlist(&state, user.id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Ids {
    ids: Vec<i64>,
}

async fn append_items(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<Ids>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    if owned(&state, user.id, id).await? {
        return Err(AppError::BadRequest("smart playlists fill themselves from their rules".into()));
    }
    let mut ids: Vec<i64> = sqlx::query_scalar("SELECT item_id FROM music_playlist_items WHERE playlist_id = ? ORDER BY position").bind(id).fetch_all(&state.db).await?;
    ids.extend(&body.ids);
    set_items(&state, user.id, id, &ids).await?;
    Ok(Json(json!({ "count": ids.len() })))
}

/// Extended M3U with paths relative to the Files root, so other players on
/// the same storage (or a Samba share of it) can open it.
async fn export_m3u(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<Response> {
    user.require_scope("read")?;
    let (row, rules) = playlist_row(&state, user.id, id).await?;
    let tracks = playlist_tracks(&state, user.id, id, rules.as_ref()).await?;
    let mut out = String::from("#EXTM3U\n");
    out.push_str(&format!("#PLAYLIST:{}\n", row.name));
    for t in &tracks {
        let (root, rel): (String, String) =
            sqlx::query_as("SELECT l.path, i.relative_path FROM media_items i JOIN media_libraries l ON l.id = i.library_id WHERE i.id = ?").bind(t.id).fetch_one(&state.db).await?;
        out.push_str(&format!("#EXTINF:{},{} - {}\n{}/{}\n", t.duration.unwrap_or(0.0).round() as i64, t.artist, t.title, root.trim_end_matches('/'), rel));
    }
    let mut response = Response::new(Body::from(out));
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("audio/x-mpegurl; charset=utf-8"));
    let safe: String = row.name.chars().map(|c| if c.is_ascii_alphanumeric() || " -_".contains(c) { c } else { '_' }).collect();
    if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{safe}.m3u8\"")) {
        response.headers_mut().insert(header::CONTENT_DISPOSITION, v);
    }
    Ok(response)
}

#[derive(Deserialize)]
struct Import {
    name: String,
    content: String,
}

/// Matches M3U entries by path (end of the path), then by "Artist - Title".
async fn import_m3u(user: AuthUser, State(state): State<AppState>, Json(body): Json<Import>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    if body.content.len() > 2 * 1024 * 1024 {
        return Err(AppError::BadRequest("the playlist file is too large".into()));
    }
    let all = find_tracks(&state, user.id, &TrackQuery { limit: Some(5000), ..TrackQuery::default() }).await?;
    let mut by_path: HashMap<String, i64> = HashMap::new();
    for t in &all {
        let (root, rel): (String, String) =
            sqlx::query_as("SELECT l.path, i.relative_path FROM media_items i JOIN media_libraries l ON l.id = i.library_id WHERE i.id = ?").bind(t.id).fetch_one(&state.db).await?;
        by_path.insert(format!("{}/{}", root.trim_end_matches('/'), rel).to_lowercase(), t.id);
    }
    let by_title: HashMap<String, i64> = all.iter().map(|t| (format!("{} - {}", t.artist, t.title).to_lowercase(), t.id)).collect();
    let mut ids = Vec::new();
    let mut missing = Vec::new();
    let mut pending_title: Option<String> = None;
    for line in body.content.lines().map(str::trim) {
        if let Some(info) = line.strip_prefix("#EXTINF:") {
            pending_title = info.split_once(',').map(|(_, t)| t.trim().to_lowercase());
            continue;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let path = line.replace('\\', "/").to_lowercase();
        let found = by_path.iter().find(|(p, _)| p.ends_with(path.trim_start_matches("./")) || path.ends_with(p.as_str())).map(|(_, id)| *id).or_else(|| pending_title.as_ref().and_then(|t| by_title.get(t).copied()));
        match found {
            Some(id) => ids.push(id),
            None => missing.push(line.to_owned()),
        }
        pending_title = None;
    }
    let id = new_playlist(&state, &user, &PlaylistInput { name: Some(body.name), description: None, rules: None, shared: None, item_ids: Some(ids.clone()) }).await?;
    Ok(Json(json!({ "id": id, "matched": ids.len(), "missing": missing.into_iter().take(50).collect::<Vec<_>>() })))
}

// ---------------------------------------------------------------------------
// Internet radio and app passwords
// ---------------------------------------------------------------------------

#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Station {
    pub id: i64,
    pub name: String,
    pub stream_url: String,
    pub homepage: Option<String>,
}

pub(crate) async fn list_stations(state: &AppState, user: i64) -> ApiResult<Vec<Station>> {
    Ok(sqlx::query_as("SELECT id, name, stream_url, homepage FROM music_radio WHERE owner_id = ? ORDER BY name COLLATE NOCASE").bind(user).fetch_all(&state.db).await?)
}

async fn stations(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Vec<Station>>> {
    user.require_scope("read")?;
    Ok(Json(list_stations(&state, user.id).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NewStation {
    name: String,
    stream_url: String,
    homepage: Option<String>,
}

fn http_url(u: &str) -> bool {
    (u.starts_with("https://") || u.starts_with("http://")) && u.len() <= 1000 && !u.chars().any(|c| c.is_whitespace() || c.is_control())
}

async fn create_station(user: AuthUser, State(state): State<AppState>, Json(s): Json<NewStation>) -> ApiResult<(StatusCode, Json<Value>)> {
    user.require_scope("read")?;
    let name = s.name.trim();
    if name.is_empty() || name.chars().count() > 100 || !http_url(&s.stream_url) || s.homepage.as_deref().is_some_and(|h| !h.is_empty() && !http_url(h)) {
        return Err(AppError::BadRequest("a station needs a name and an http(s) stream address".into()));
    }
    let id: i64 = sqlx::query_scalar("INSERT INTO music_radio (owner_id, name, stream_url, homepage, created_at) VALUES (?, ?, ?, ?, ?) RETURNING id")
        .bind(user.id)
        .bind(name)
        .bind(&s.stream_url)
        .bind(s.homepage.filter(|h| !h.is_empty()))
        .bind(db::now())
        .fetch_one(&state.db)
        .await?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

async fn delete_station(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<StatusCode> {
    user.require_scope("read")?;
    let done = sqlx::query("DELETE FROM music_radio WHERE id = ? AND owner_id = ?").bind(id).bind(user.id).execute(&state.db).await?;
    if done.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn app_passwords(user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    user.require_scope("read")?;
    let rows: Vec<(i64, String, i64, Option<i64>)> =
        sqlx::query_as("SELECT id, name, created_at, last_used_at FROM music_app_passwords WHERE user_id = ? ORDER BY created_at DESC").bind(user.id).fetch_all(&state.db).await?;
    Ok(Json(json!(rows.into_iter().map(|(id, name, created, used)| json!({"id": id, "name": name, "createdAt": created, "lastUsedAt": used})).collect::<Vec<_>>())))
}

#[derive(Deserialize)]
struct NewAppPassword {
    name: String,
}

async fn create_app_password(user: AuthUser, State(state): State<AppState>, Json(b): Json<NewAppPassword>) -> ApiResult<(StatusCode, Json<Value>)> {
    user.require_scope("read")?;
    if user.token_scopes.is_some() {
        return Err(AppError::Forbidden("sign in with your account to create app passwords".into()));
    }
    let name = b.name.trim();
    if name.is_empty() || name.chars().count() > 60 {
        return Err(AppError::BadRequest("name the app (1 to 60 characters)".into()));
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM music_app_passwords WHERE user_id = ?").bind(user.id).fetch_one(&state.db).await?;
    if count >= 20 {
        return Err(AppError::Conflict("you can have at most 20 app passwords".into()));
    }
    // 24 characters from an unambiguous alphabet: easy to type on a phone.
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut raw = [0u8; 24];
    OsRng.fill_bytes(&mut raw);
    let secret: String = raw.iter().map(|b| ALPHABET[*b as usize % ALPHABET.len()] as char).collect();
    // Stored encrypted with the server's secret key; shown to the person once.
    let sealed = state.keys.seal_secret(&secret).map_err(|e| AppError::Internal(anyhow::anyhow!(e)))?;
    let id: i64 = sqlx::query_scalar("INSERT INTO music_app_passwords (user_id, name, secret, created_at) VALUES (?, ?, ?, ?) RETURNING id")
        .bind(user.id)
        .bind(name)
        .bind(&sealed)
        .bind(db::now())
        .fetch_one(&state.db)
        .await?;
    db::audit(&state.db, Some(&user.username), "music.app_password_created", Some(name), None).await;
    Ok((StatusCode::CREATED, Json(json!({ "id": id, "username": user.username, "password": secret }))))
}

async fn delete_app_password(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<StatusCode> {
    user.require_scope("read")?;
    let done = sqlx::query("DELETE FROM music_app_passwords WHERE id = ? AND user_id = ?").bind(id).bind(user.id).execute(&state.db).await?;
    if done.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lrc_lines_with_several_stamps() {
        let lines = parse_lrc("[ar:Someone]\n[00:12.50]First line\n[00:05.00][01:00.25]Chorus\nno stamp");
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], LyricLine { time: 5.0, text: "Chorus".into() });
        assert_eq!(lines[1].time, 12.5);
        assert_eq!(lines[2], LyricLine { time: 60.25, text: "Chorus".into() });
    }
}
