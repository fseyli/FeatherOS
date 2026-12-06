//! Subsonic / OpenSubsonic API (`/rest/*.view`), so existing music players
//! (Symfonium, Feishin, DSub, Substreamer, play:Sub…) can use Feather Music.
//!
//! Sign-in uses an app password made in Feather Music (never the account
//! password): plain `p=` (or `p=enc:hex`) or the token scheme `t=md5(pw+s)`.
//! Replies are XML by default and JSON with `f=json`.

use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    http::{HeaderValue, Method, header},
    response::Response,
    routing::any,
};
use md5::{Digest, Md5};
use serde_json::{Map, Value, json};

use super::{
    files,
    music::{self, ListQuery, PlaylistInput, Track, TrackQuery},
};
use crate::{
    auth::AuthUser,
    db,
    error::AppError,
    media::{indexer, thumbs},
    state::AppState,
};

const API_VERSION: &str = "1.16.1";

pub fn router() -> Router<AppState> {
    Router::new().route("/{method}", any(dispatch))
}

struct Params(Vec<(String, String)>);

impl Params {
    fn get(&self, k: &str) -> Option<&str> {
        self.0.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str())
    }
    fn all(&self, k: &str) -> Vec<&str> {
        self.0.iter().filter(|(key, _)| key == k).map(|(_, v)| v.as_str()).collect()
    }
    fn num(&self, k: &str) -> Option<i64> {
        self.get(k).and_then(|v| v.parse().ok())
    }
}

enum Fail {
    Missing(&'static str),
    Auth,
    NotFound,
    Denied(String),
    Other(String),
}

impl From<AppError> for Fail {
    fn from(e: AppError) -> Self {
        match e {
            AppError::NotFound => Fail::NotFound,
            AppError::Forbidden(m) => Fail::Denied(m),
            other => Fail::Other(other.to_string()),
        }
    }
}

impl From<sqlx::Error> for Fail {
    fn from(e: sqlx::Error) -> Self {
        Fail::Other(e.to_string())
    }
}

type Out = Result<Value, Fail>;

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Subsonic XML: scalars become attributes, objects and arrays become child
/// elements; a `value` key becomes text content.
fn to_xml(name: &str, v: &Value, out: &mut String) {
    match v {
        Value::Array(items) => {
            for item in items {
                to_xml(name, item, out);
            }
        }
        Value::Object(map) => {
            out.push('<');
            out.push_str(name);
            if name == "subsonic-response" {
                out.push_str(" xmlns=\"http://subsonic.org/restapi\"");
            }
            let mut text = None;
            for (k, val) in map {
                match val {
                    Value::Object(_) | Value::Array(_) => {}
                    Value::Null => {}
                    _ if k == "value" => text = Some(scalar(val)),
                    _ => {
                        out.push_str(&format!(" {k}=\"{}\"", xml_escape(&scalar(val))));
                    }
                }
            }
            out.push('>');
            if let Some(t) = text {
                out.push_str(&xml_escape(&t));
            }
            for (k, val) in map {
                if matches!(val, Value::Object(_) | Value::Array(_)) {
                    to_xml(k, val, out);
                }
            }
            out.push_str(&format!("</{name}>"));
        }
        other => {
            out.push_str(&format!("<{name}>{}</{name}>", xml_escape(&scalar(other))));
        }
    }
}

fn scalar(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn envelope(ok: bool, body: Map<String, Value>) -> Value {
    let mut root = Map::new();
    root.insert("status".into(), json!(if ok { "ok" } else { "failed" }));
    root.insert("version".into(), json!(API_VERSION));
    root.insert("type".into(), json!("feather"));
    root.insert("serverVersion".into(), json!(env!("CARGO_PKG_VERSION")));
    root.insert("openSubsonic".into(), json!(true));
    root.extend(body);
    json!({ "subsonic-response": root })
}

fn reply(params: &Params, value: Value) -> Response {
    let json = params.get("f") == Some("json");
    let (ctype, body) = if json {
        ("application/json", value.to_string())
    } else {
        let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
        to_xml("subsonic-response", &value["subsonic-response"], &mut xml);
        ("application/xml; charset=utf-8", xml)
    };
    let mut r = Response::new(Body::from(body));
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(ctype));
    r
}

fn failure(params: &Params, fail: Fail) -> Response {
    let (code, message) = match fail {
        Fail::Missing(p) => (10, format!("Required parameter is missing: {p}")),
        Fail::Auth => (40, "Wrong username or password. Use an app password from Feather Music.".to_owned()),
        Fail::Denied(m) => (50, m),
        Fail::NotFound => (70, "The requested data was not found.".to_owned()),
        Fail::Other(m) => (0, m),
    };
    let mut body = Map::new();
    body.insert("error".into(), json!({ "code": code, "message": message }));
    reply(params, envelope(false, body))
}

fn md5_hex(s: &str) -> String {
    hex::encode(Md5::digest(s.as_bytes()))
}

async fn authenticate(state: &AppState, p: &Params) -> Result<AuthUser, Fail> {
    let username = p.get("u").ok_or(Fail::Missing("u"))?;
    let row: Option<(i64, String)> = sqlx::query_as("SELECT id, role FROM users WHERE username = ?").bind(username).fetch_optional(&state.db).await?;
    let Some((id, role)) = row else { return Err(Fail::Auth) };
    let secrets: Vec<(i64, String)> = sqlx::query_as("SELECT id, secret FROM music_app_passwords WHERE user_id = ?").bind(id).fetch_all(&state.db).await?;
    let given = p.get("p").map(|pw| match pw.strip_prefix("enc:") {
        Some(hexed) => hex::decode(hexed).ok().and_then(|b| String::from_utf8(b).ok()).unwrap_or_default(),
        None => pw.to_owned(),
    });
    let token = p.get("t").zip(p.get("s"));
    for (pid, sealed) in secrets {
        let Some(secret) = state.keys.open_secret(&sealed) else { continue };
        let ok = match (&given, token) {
            (Some(pw), _) => subtle::ConstantTimeEq::ct_eq(pw.as_bytes(), secret.as_bytes()).into(),
            (None, Some((t, salt))) => subtle::ConstantTimeEq::ct_eq(md5_hex(&format!("{secret}{salt}")).as_bytes(), t.to_ascii_lowercase().as_bytes()).into(),
            _ => false,
        };
        if ok {
            let _ = sqlx::query("UPDATE music_app_passwords SET last_used_at = ? WHERE id = ?").bind(db::now()).bind(pid).execute(&state.db).await;
            return Ok(AuthUser { id, username: username.to_owned(), role, totp_enabled: false, session_id: None, token_scopes: Some(vec!["read".into()]), token_id: None });
        }
    }
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    Err(Fail::Auth)
}

async fn dispatch(State(state): State<AppState>, req: Request) -> Response {
    let method = req.uri().path().rsplit('/').next().unwrap_or_default().trim_end_matches(".view").to_owned();
    let mut pairs: Vec<(String, String)> = serde_urlencoded::from_str(req.uri().query().unwrap_or_default()).unwrap_or_default();
    let is_form = req.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|c| c.starts_with("application/x-www-form-urlencoded"));
    let (parts, body) = req.into_parts();
    if parts.method == Method::POST && is_form {
        if let Ok(bytes) = axum::body::to_bytes(body, 1024 * 1024).await {
            pairs.extend(serde_urlencoded::from_bytes::<Vec<(String, String)>>(&bytes).unwrap_or_default());
        }
    }
    let params = Params(pairs);
    let user = match authenticate(&state, &params).await {
        Ok(u) => u,
        Err(f) => return failure(&params, f),
    };
    // Binary answers first (they are not wrapped in subsonic-response).
    let request = Request::from_parts(parts, Body::empty());
    let binary = match method.as_str() {
        "stream" | "download" => Some(stream(&state, &user, &params, request, method == "download").await),
        "getCoverArt" => Some(cover(&state, &user, &params, request).await),
        _ => None,
    };
    if let Some(result) = binary {
        return result.unwrap_or_else(|f| failure(&params, f));
    }
    match handle(&state, &user, &method, &params).await {
        Ok(Value::Object(map)) => reply(&params, envelope(true, map)),
        Ok(_) => reply(&params, envelope(true, Map::new())),
        Err(f) => failure(&params, f),
    }
}

fn id_of(s: &str, prefix: &str) -> Option<i64> {
    s.strip_prefix(prefix).unwrap_or(s).parse().ok()
}

fn suffix(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

fn content_type(ext: &str) -> &'static str {
    match ext {
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "m4a" | "aac" | "alac" => "audio/mp4",
        "ogg" | "oga" => "audio/ogg",
        "opus" => "audio/opus",
        "wav" => "audio/wav",
        "aif" | "aiff" => "audio/aiff",
        "wma" => "audio/x-ms-wma",
        _ => "application/octet-stream",
    }
}

fn iso(secs: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp(secs).ok().and_then(|t| t.format(&time::format_description::well_known::Rfc3339).ok()).unwrap_or_default()
}

fn song(t: &Track) -> Value {
    let ext = suffix(&t.name);
    let mut v = json!({
        "id": t.id.to_string(), "parent": t.album_id.map(|a| format!("al-{a}")), "isDir": false, "title": t.title, "album": t.album,
        "artist": t.artist, "albumArtist": t.album_artist, "track": t.track_no, "discNumber": t.disc_no, "year": t.year, "genre": t.genre,
        "coverArt": t.thumb.map(|_| t.id.to_string()), "size": t.size, "contentType": content_type(&ext), "suffix": ext,
        "duration": t.duration.map(|d| d.round() as i64), "bitRate": t.bitrate, "samplingRate": t.sample_rate, "bitDepth": t.bit_depth,
        "channelCount": t.channels, "albumId": t.album_id.map(|a| format!("al-{a}")), "artistId": t.artist_id.map(|a| format!("ar-{a}")),
        "type": "music", "mediaType": "song", "isVideo": false, "playCount": t.plays, "userRating": t.rating,
        "created": t.added_at.map(iso), "path": format!("{}/{}/{}", t.album_artist, t.album, t.name),
    });
    if t.favorite {
        v["starred"] = json!(iso(db::now()));
    }
    if t.track_gain.is_some() || t.album_gain.is_some() {
        v["replayGain"] = json!({ "trackGain": t.track_gain, "albumGain": t.album_gain });
    }
    strip_nulls(v)
}

fn strip_nulls(v: Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(m.into_iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k, strip_nulls(v))).collect()),
        other => other,
    }
}

fn album_json(a: &music::AlbumRow) -> Value {
    strip_nulls(json!({
        "id": format!("al-{}", a.id), "name": a.name, "title": a.name, "album": a.name, "artist": a.artist, "artistId": format!("ar-{}", a.artist_id),
        "parent": format!("ar-{}", a.artist_id), "isDir": true, "coverArt": a.cover_id.map(|_| format!("al-{}", a.id)), "songCount": a.track_count,
        "duration": a.duration.round() as i64, "year": a.year, "genre": a.genre, "created": a.added_at.map(iso), "playCount": a.plays,
    }))
}

fn artist_json(a: &music::ArtistRow) -> Value {
    strip_nulls(json!({ "id": format!("ar-{}", a.id), "name": a.name, "albumCount": a.album_count, "coverArt": a.cover_id.map(|_| format!("ar-{}", a.id)) }))
}

fn list(sort: &str, size: i64, offset: i64) -> ListQuery {
    ListQuery { q: String::new(), sort: Some(sort.into()), genre: None, year: None, offset, limit: Some(size) }
}

fn index_letter(name: &str) -> String {
    let n = name.trim_start_matches("The ").trim_start_matches("the ");
    n.chars().next().filter(|c| c.is_alphabetic()).map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "#".into())
}

async fn handle(state: &AppState, user: &AuthUser, method: &str, p: &Params) -> Out {
    let uid = user.id;
    Ok(match method {
        "ping" => json!({}),
        "getLicense" => json!({ "license": { "valid": true, "email": "", "licenseExpires": "2099-12-31T00:00:00Z" } }),
        "getOpenSubsonicExtensions" => json!({ "openSubsonicExtensions": [
            { "name": "songLyrics", "versions": [1] }, { "name": "formPost", "versions": [1] }, { "name": "transcodeOffset", "versions": [1] },
        ] }),
        "getUser" => json!({ "user": { "username": user.username, "scrobblingEnabled": true, "adminRole": false, "settingsRole": false,
            "downloadRole": true, "uploadRole": false, "playlistRole": true, "coverArtRole": true, "commentRole": false, "podcastRole": false,
            "streamRole": true, "jukeboxRole": false, "shareRole": false, "folder": [1] } }),
        "getMusicFolders" => json!({ "musicFolders": { "musicFolder": [{ "id": 1, "name": "Music" }] } }),
        "getIndexes" | "getArtists" => {
            let mut l = list("name", 5000, 0);
            l.sort = None;
            let artists = music::find_artists(state, uid, &l).await?;
            let mut by: std::collections::BTreeMap<String, Vec<Value>> = Default::default();
            for a in &artists {
                by.entry(index_letter(&a.name)).or_default().push(artist_json(a));
            }
            let index: Vec<Value> = by.into_iter().map(|(k, v)| json!({ "name": k, "artist": v })).collect();
            let key = if method == "getIndexes" { "indexes" } else { "artists" };
            json!({ key: { "ignoredArticles": "The", "lastModified": db::now() * 1000, "index": index } })
        }
        "getArtist" => {
            let id = id_of(p.get("id").ok_or(Fail::Missing("id"))?, "ar-").ok_or(Fail::NotFound)?;
            let name: String = sqlx::query_scalar("SELECT name FROM music_artists WHERE id = ?").bind(id).fetch_optional(&state.db).await?.ok_or(Fail::NotFound)?;
            let albums = music::find_albums(state, uid, &list("year", 500, 0), Some(id), None).await?;
            json!({ "artist": { "id": format!("ar-{id}"), "name": name, "albumCount": albums.len(), "album": albums.iter().map(album_json).collect::<Vec<_>>() } })
        }
        "getArtistInfo" | "getArtistInfo2" => {
            let id = id_of(p.get("id").ok_or(Fail::Missing("id"))?, "ar-").ok_or(Fail::NotFound)?;
            let related: Vec<(i64, String)> = sqlx::query_as(
                "SELECT DISTINCT ar.id, ar.name FROM media_audio a JOIN music_artists ar ON ar.id = a.artist_id
                 WHERE a.genre IN (SELECT genre FROM media_audio WHERE artist_id = ? AND genre IS NOT NULL) AND ar.id <> ? LIMIT 10",
            )
            .bind(id)
            .bind(id)
            .fetch_all(&state.db)
            .await?;
            let key = if method == "getArtistInfo" { "artistInfo" } else { "artistInfo2" };
            json!({ key: { "similarArtist": related.into_iter().map(|(i, n)| json!({"id": format!("ar-{i}"), "name": n})).collect::<Vec<_>>() } })
        }
        "getAlbum" => {
            let id = id_of(p.get("id").ok_or(Fail::Missing("id"))?, "al-").ok_or(Fail::NotFound)?;
            let a = music::find_albums(state, uid, &list("name", 1, 0), None, Some(id)).await?.into_iter().next().ok_or(Fail::NotFound)?;
            let tracks = music::find_tracks(state, uid, &TrackQuery { album: Some(id), limit: Some(2000), ..TrackQuery::default() }).await?;
            let mut v = album_json(&a);
            v["song"] = json!(tracks.iter().map(song).collect::<Vec<_>>());
            json!({ "album": v })
        }
        "getMusicDirectory" => {
            let raw = p.get("id").ok_or(Fail::Missing("id"))?;
            if let Some(ar) = raw.strip_prefix("ar-").and_then(|v| v.parse().ok()) {
                let name: String = sqlx::query_scalar("SELECT name FROM music_artists WHERE id = ?").bind(ar).fetch_optional(&state.db).await?.ok_or(Fail::NotFound)?;
                let albums = music::find_albums(state, uid, &list("year", 500, 0), Some(ar), None).await?;
                json!({ "directory": { "id": raw, "name": name, "child": albums.iter().map(album_json).collect::<Vec<_>>() } })
            } else {
                let id = id_of(raw, "al-").ok_or(Fail::NotFound)?;
                let a = music::find_albums(state, uid, &list("name", 1, 0), None, Some(id)).await?.into_iter().next().ok_or(Fail::NotFound)?;
                let tracks = music::find_tracks(state, uid, &TrackQuery { album: Some(id), limit: Some(2000), ..TrackQuery::default() }).await?;
                json!({ "directory": { "id": raw, "parent": format!("ar-{}", a.artist_id), "name": a.name, "child": tracks.iter().map(song).collect::<Vec<_>>() } })
            }
        }
        "getSong" => {
            let id = id_of(p.get("id").ok_or(Fail::Missing("id"))?, "").ok_or(Fail::NotFound)?;
            json!({ "song": song(&one_track(state, uid, id).await?) })
        }
        "getAlbumList" | "getAlbumList2" => {
            let size = p.num("size").unwrap_or(10).clamp(1, 500);
            let offset = p.num("offset").unwrap_or(0).max(0);
            let kind = p.get("type").ok_or(Fail::Missing("type"))?;
            let mut l = list("name", size, offset);
            l.sort = Some(match kind {
                "random" => "random",
                "newest" => "recent",
                "frequent" | "recent" => "played",
                "alphabeticalByArtist" => "artist",
                "byYear" => "year",
                _ => "name",
            }.into());
            if kind == "byGenre" {
                l.genre = Some(p.get("genre").ok_or(Fail::Missing("genre"))?.to_owned());
            }
            let mut albums = music::find_albums(state, uid, &l, None, None).await?;
            if kind == "starred" {
                let starred: Vec<i64> = sqlx::query_scalar("SELECT DISTINCT a.album_id FROM media_state s JOIN media_audio a ON a.item_id = s.item_id WHERE s.user_id = ? AND s.favorite = 1").bind(uid).fetch_all(&state.db).await?;
                albums.retain(|a| starred.contains(&a.id));
            }
            if kind == "byYear" {
                let (from, to) = (p.num("fromYear").unwrap_or(0), p.num("toYear").unwrap_or(9999));
                let (lo, hi) = (from.min(to), from.max(to));
                albums.retain(|a| a.year.is_some_and(|y| (lo..=hi).contains(&y)));
            }
            let key = if method == "getAlbumList" { "albumList" } else { "albumList2" };
            json!({ key: { "album": albums.iter().map(album_json).collect::<Vec<_>>() } })
        }
        "getRandomSongs" => {
            let size = p.num("size").unwrap_or(10).clamp(1, 500);
            let mut tracks = music::find_tracks(state, uid, &TrackQuery { sort: Some("random".into()), limit: Some(size), genre: p.get("genre").map(str::to_owned), ..TrackQuery::default() }).await?;
            if let (Some(from), Some(to)) = (p.num("fromYear"), p.num("toYear")) {
                tracks.retain(|t| t.year.is_some_and(|y| (from..=to).contains(&y)));
            }
            json!({ "randomSongs": { "song": tracks.iter().map(song).collect::<Vec<_>>() } })
        }
        "getSongsByGenre" => {
            let genre = p.get("genre").ok_or(Fail::Missing("genre"))?;
            let tracks = music::find_tracks(state, uid, &TrackQuery { genre: Some(genre.to_owned()), limit: Some(p.num("count").unwrap_or(10).clamp(1, 500)), offset: p.num("offset").unwrap_or(0).max(0), ..TrackQuery::default() }).await?;
            json!({ "songsByGenre": { "song": tracks.iter().map(song).collect::<Vec<_>>() } })
        }
        "getGenres" => {
            let g = music::find_genres(state, uid).await?;
            json!({ "genres": { "genre": g.iter().map(|x| json!({ "value": x.name, "songCount": x.track_count, "albumCount": x.album_count })).collect::<Vec<_>>() } })
        }
        "getTopSongs" => {
            let name = p.get("artist").ok_or(Fail::Missing("artist"))?;
            let id: Option<i64> = sqlx::query_scalar("SELECT id FROM music_artists WHERE name = ?").bind(name).fetch_optional(&state.db).await?;
            let tracks = match id {
                Some(id) => music::find_tracks(state, uid, &TrackQuery { artist: Some(id), sort: Some("played".into()), limit: Some(p.num("count").unwrap_or(50).clamp(1, 500)), ..TrackQuery::default() }).await?,
                None => Vec::new(),
            };
            json!({ "topSongs": { "song": tracks.iter().map(song).collect::<Vec<_>>() } })
        }
        "getSimilarSongs" | "getSimilarSongs2" => {
            let raw = p.get("id").ok_or(Fail::Missing("id"))?;
            let artist = if let Some(a) = raw.strip_prefix("ar-").and_then(|v| v.parse().ok()) {
                a
            } else if let Some(al) = raw.strip_prefix("al-").and_then(|v| v.parse::<i64>().ok()) {
                sqlx::query_scalar("SELECT artist_id FROM music_albums WHERE id = ?").bind(al).fetch_optional(&state.db).await?.ok_or(Fail::NotFound)?
            } else {
                one_track(state, uid, raw.parse().map_err(|_| Fail::NotFound)?).await?.artist_id.ok_or(Fail::NotFound)?
            };
            let tracks = music::mix_for(state, uid, artist, p.num("count").unwrap_or(50).clamp(1, 500)).await?;
            let key = if method == "getSimilarSongs" { "similarSongs" } else { "similarSongs2" };
            json!({ key: { "song": tracks.iter().map(song).collect::<Vec<_>>() } })
        }
        "search2" | "search3" => {
            let q = p.get("query").unwrap_or_default().trim_matches('"').to_owned();
            let mut l = list("name", p.num("artistCount").unwrap_or(20).clamp(0, 500), p.num("artistOffset").unwrap_or(0));
            l.sort = None;
            l.q = q.clone();
            let artists = if l.limit == Some(0) { Vec::new() } else { music::find_artists(state, uid, &l).await? };
            let mut la = list("name", p.num("albumCount").unwrap_or(20).clamp(1, 500), p.num("albumOffset").unwrap_or(0));
            la.q = q.clone();
            let albums = if p.num("albumCount") == Some(0) { Vec::new() } else { music::find_albums(state, uid, &la, None, None).await? };
            let tracks = if p.num("songCount") == Some(0) {
                Vec::new()
            } else {
                music::find_tracks(state, uid, &TrackQuery { q, limit: Some(p.num("songCount").unwrap_or(20).clamp(1, 500)), offset: p.num("songOffset").unwrap_or(0).max(0), sort: Some("title".into()), ..TrackQuery::default() }).await?
            };
            let key = if method == "search2" { "searchResult2" } else { "searchResult3" };
            json!({ key: { "artist": artists.iter().map(artist_json).collect::<Vec<_>>(), "album": albums.iter().map(album_json).collect::<Vec<_>>(), "song": tracks.iter().map(song).collect::<Vec<_>>() } })
        }
        "getStarred" | "getStarred2" => {
            let tracks = music::find_tracks(state, uid, &TrackQuery { favorite: true, limit: Some(5000), ..TrackQuery::default() }).await?;
            let key = if method == "getStarred" { "starred" } else { "starred2" };
            json!({ key: { "song": tracks.iter().map(song).collect::<Vec<_>>() } })
        }
        "star" | "unstar" => {
            let on = method == "star";
            let mut ids: Vec<i64> = p.all("id").iter().filter_map(|v| v.parse().ok()).collect();
            for al in p.all("albumId").iter().filter_map(|v| id_of(v, "al-")) {
                ids.extend(music::find_tracks(state, uid, &TrackQuery { album: Some(al), limit: Some(2000), ..TrackQuery::default() }).await?.iter().map(|t| t.id));
            }
            for id in ids {
                one_track(state, uid, id).await?;
                sqlx::query("INSERT INTO media_state (user_id, item_id, favorite) VALUES (?, ?, ?) ON CONFLICT (user_id, item_id) DO UPDATE SET favorite = excluded.favorite").bind(uid).bind(id).bind(on).execute(&state.db).await?;
            }
            json!({})
        }
        "setRating" => {
            let id = id_of(p.get("id").ok_or(Fail::Missing("id"))?, "").ok_or(Fail::NotFound)?;
            music::set_rating(state, uid, id, p.num("rating").ok_or(Fail::Missing("rating"))?).await?;
            json!({})
        }
        "scrobble" => {
            // Only completed plays (`submission` true or missing) count.
            if p.get("submission") != Some("false") {
                let times = p.all("time");
                for (n, id) in p.all("id").iter().enumerate() {
                    let id: i64 = id.parse().map_err(|_| Fail::NotFound)?;
                    let at = times.get(n).and_then(|t| t.parse::<i64>().ok()).map_or(db::now(), |ms| ms / 1000);
                    let secs = one_track(state, uid, id).await?.duration.unwrap_or(0.0);
                    music::add_play(state, uid, id, secs, at).await?;
                }
            }
            json!({})
        }
        "getNowPlaying" => json!({ "nowPlaying": {} }),
        "getPlaylists" => {
            let rows = music::list_playlists(state, uid).await?;
            json!({ "playlists": { "playlist": rows.iter().map(|r| json!({
                "id": r.id.to_string(), "name": r.name, "comment": r.description, "owner": r.owner_name, "public": r.shared,
                "songCount": r.track_count, "duration": 0, "created": iso(r.created_at), "changed": iso(r.updated_at),
            })).collect::<Vec<_>>() } })
        }
        "getPlaylist" => {
            let id = id_of(p.get("id").ok_or(Fail::Missing("id"))?, "").ok_or(Fail::NotFound)?;
            let (row, rules) = music::playlist_row(state, uid, id).await?;
            let tracks = music::playlist_tracks(state, uid, id, rules.as_ref()).await?;
            json!({ "playlist": {
                "id": row.id.to_string(), "name": row.name, "comment": row.description, "owner": row.owner_name, "public": row.shared,
                "songCount": tracks.len(), "duration": tracks.iter().filter_map(|t| t.duration).sum::<f64>().round() as i64,
                "created": iso(row.created_at), "changed": iso(row.updated_at), "entry": tracks.iter().map(song).collect::<Vec<_>>(),
            } })
        }
        "createPlaylist" => {
            let ids: Vec<i64> = p.all("songId").iter().filter_map(|v| v.parse().ok()).collect();
            if let Some(existing) = p.num("playlistId") {
                music::change_playlist(state, uid, existing, &PlaylistInput { name: p.get("name").map(str::to_owned), description: None, rules: None, shared: None, item_ids: Some(ids) }).await?;
                return Box::pin(handle(state, user, "getPlaylist", &Params(vec![("id".into(), existing.to_string())]))).await;
            }
            let id = music::new_playlist(state, user, &PlaylistInput { name: Some(p.get("name").ok_or(Fail::Missing("name"))?.to_owned()), description: None, rules: None, shared: None, item_ids: Some(ids) }).await?;
            return Box::pin(handle(state, user, "getPlaylist", &Params(vec![("id".into(), id.to_string())]))).await;
        }
        "updatePlaylist" => {
            let id = p.num("playlistId").ok_or(Fail::Missing("playlistId"))?;
            let adds: Vec<i64> = p.all("songIdToAdd").iter().filter_map(|v| v.parse().ok()).collect();
            let removes: Vec<usize> = p.all("songIndexToRemove").iter().filter_map(|v| v.parse().ok()).collect();
            let items = if adds.is_empty() && removes.is_empty() {
                None
            } else {
                let mut cur: Vec<i64> = sqlx::query_scalar("SELECT item_id FROM music_playlist_items WHERE playlist_id = ? ORDER BY position").bind(id).fetch_all(&state.db).await?;
                let mut idx = removes;
                idx.sort_unstable_by(|a, b| b.cmp(a));
                for i in idx {
                    if i < cur.len() {
                        cur.remove(i);
                    }
                }
                cur.extend(adds);
                Some(cur)
            };
            music::change_playlist(state, uid, id, &PlaylistInput {
                name: p.get("name").map(str::to_owned), description: p.get("comment").map(str::to_owned), rules: None,
                shared: p.get("public").map(|v| v == "true"), item_ids: items,
            })
            .await?;
            json!({})
        }
        "deletePlaylist" => {
            music::remove_playlist(state, uid, p.num("id").ok_or(Fail::Missing("id"))?).await?;
            json!({})
        }
        "getLyrics" => {
            let (artist, title) = (p.get("artist").unwrap_or_default(), p.get("title").unwrap_or_default());
            let tracks = music::find_tracks(state, uid, &TrackQuery { q: title.to_owned(), limit: Some(20), ..TrackQuery::default() }).await?;
            match tracks.iter().find(|t| t.title.eq_ignore_ascii_case(title) && (artist.is_empty() || t.artist.eq_ignore_ascii_case(artist))) {
                Some(t) => {
                    let l = music::lyrics_for(state, uid, t.id).await?;
                    json!({ "lyrics": { "artist": t.artist, "title": t.title, "value": l["plain"].as_str().unwrap_or_default() } })
                }
                None => json!({ "lyrics": {} }),
            }
        }
        "getLyricsBySongId" => {
            let id = id_of(p.get("id").ok_or(Fail::Missing("id"))?, "").ok_or(Fail::NotFound)?;
            let t = one_track(state, uid, id).await?;
            let l = music::lyrics_for(state, uid, id).await?;
            let mut lists = Vec::new();
            if let Some(lines) = l["synced"].as_array() {
                lists.push(json!({ "lang": "xxx", "synced": true, "displayArtist": t.artist, "displayTitle": t.title,
                    "line": lines.iter().map(|x| json!({ "start": (x["time"].as_f64().unwrap_or(0.0) * 1000.0) as i64, "value": x["text"] })).collect::<Vec<_>>() }));
            } else if let Some(plain) = l["plain"].as_str() {
                lists.push(json!({ "lang": "xxx", "synced": false, "displayArtist": t.artist, "displayTitle": t.title,
                    "line": plain.lines().map(|x| json!({ "value": x })).collect::<Vec<_>>() }));
            }
            json!({ "lyricsList": { "structuredLyrics": lists } })
        }
        "getInternetRadioStations" => {
            let s = music::list_stations(state, uid).await?;
            json!({ "internetRadioStations": { "internetRadioStation": s.iter().map(|x| strip_nulls(json!({ "id": x.id.to_string(), "name": x.name, "streamUrl": x.stream_url, "homePageUrl": x.homepage }))).collect::<Vec<_>>() } })
        }
        "getScanStatus" => json!({ "scanStatus": { "scanning": false } }),
        _ => return Err(Fail::Other(format!("{method} is not supported by Feather"))),
    })
}

async fn one_track(state: &AppState, user: i64, id: i64) -> Result<Track, Fail> {
    let mut sql = music::track_query(user);
    sql.push(" AND i.id = ").push_bind(id);
    sql.build_query_as::<Track>().fetch_optional(&state.db).await?.ok_or(Fail::NotFound)
}

async fn track_path(state: &AppState, id: i64) -> Result<std::path::PathBuf, Fail> {
    let (root, rel): (String, String) =
        sqlx::query_as("SELECT l.path, i.relative_path FROM media_items i JOIN media_libraries l ON l.id = i.library_id WHERE i.id = ?").bind(id).fetch_one(&state.db).await?;
    let state = state.clone();
    let vp = format!("{}/{rel}", root.trim_end_matches('/'));
    Ok(tokio::task::spawn_blocking(move || indexer::resolve_visible(&state, &vp)).await.map_err(|e| Fail::Other(e.to_string()))??)
}

/// Original file (with Range), or MP3/Opus at a lower bitrate when asked.
async fn stream(state: &AppState, user: &AuthUser, p: &Params, request: Request, download: bool) -> Result<Response, Fail> {
    let id = id_of(p.get("id").ok_or(Fail::Missing("id"))?, "").ok_or(Fail::NotFound)?;
    let track = one_track(state, user.id, id).await?;
    let path = track_path(state, id).await?;
    let format = p.get("format").unwrap_or("raw");
    let max_kbps = p.num("maxBitRate").filter(|b| *b > 0);
    let file_kbps = track.bitrate.unwrap_or(i64::MAX);
    let ext = suffix(&track.name);
    let transcode = !download && ((format != "raw" && format != ext) || max_kbps.is_some_and(|m| m < file_kbps));
    if !transcode {
        return Ok(files::serve_file(path, !download, request).await?);
    }
    let codec = if format == "opus" { "opus" } else { "mp3" };
    let kbps = max_kbps.unwrap_or(192).clamp(32, 320);
    let offset = p.num("timeOffset").unwrap_or(0).max(0);
    let slot = state.media_transcode.clone().try_acquire_owned().map_err(|_| Fail::Other("the server is busy converting other media".into()))?;
    let mut cmd = tokio::process::Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-protocol_whitelist", "file,pipe", "-ss", &offset.to_string(), "-i"])
        .arg(&path)
        .args(["-map", "0:a:0", "-vn"]);
    if codec == "opus" {
        cmd.args(["-c:a", "libopus", "-b:a", &format!("{kbps}k"), "-f", "ogg", "pipe:1"]);
    } else {
        cmd.args(["-c:a", "libmp3lame", "-b:a", &format!("{kbps}k"), "-f", "mp3", "pipe:1"]);
    }
    let mut child = cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| Fail::Other("FFmpeg is needed to convert this track".into()))?;
    let stdout = child.stdout.take().ok_or_else(|| Fail::Other("no ffmpeg output".into()))?;
    let reader = tokio_util::io::ReaderStream::new(stdout);
    use futures_util::StreamExt;
    let body = futures_util::stream::unfold((reader, child, slot), |(mut r, c, s)| async move { r.next().await.map(|chunk| (chunk, (r, c, s))) });
    let mut response = Response::new(Body::from_stream(body));
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(if codec == "opus" { "audio/ogg" } else { "audio/mpeg" }));
    Ok(response)
}

/// Cover art for a track, album (`al-`) or artist (`ar-`), at about the size asked.
async fn cover(state: &AppState, user: &AuthUser, p: &Params, request: Request) -> Result<Response, Fail> {
    let raw = p.get("id").ok_or(Fail::Missing("id"))?;
    let item: i64 = if let Some(al) = raw.strip_prefix("al-").and_then(|v| v.parse::<i64>().ok()) {
        music::find_albums(state, user.id, &list("name", 1, 0), None, Some(al)).await?.into_iter().next().and_then(|a| a.cover_id).ok_or(Fail::NotFound)?
    } else if let Some(ar) = raw.strip_prefix("ar-").and_then(|v| v.parse::<i64>().ok()) {
        let mut l = list("name", 1, 0);
        l.sort = Some("played".into());
        music::find_albums(state, user.id, &l, Some(ar), None).await?.into_iter().find_map(|a| a.cover_id).ok_or(Fail::NotFound)?
    } else {
        raw.parse().map_err(|_| Fail::NotFound)?
    };
    let version = one_track(state, user.id, item).await?.thumb.ok_or(Fail::NotFound)?;
    let size = if p.num("size").is_some_and(|s| s <= 400) { thumbs::Size::Thumb } else { thumbs::Size::Preview };
    let mut response = files::serve_file(thumbs::path(&state.media.cache_dir, item, version, size), true, request).await?;
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=86400"));
    response.headers_mut().remove(header::CONTENT_DISPOSITION);
    response.headers_mut().remove(header::CONTENT_SECURITY_POLICY);
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_shape_matches_subsonic() {
        let v = envelope(true, {
            let mut m = Map::new();
            m.insert("genres".into(), json!({ "genre": [{ "value": "Rock & Roll", "songCount": 2 }, { "value": "Jazz", "songCount": 1 }] }));
            m
        });
        let mut xml = String::new();
        to_xml("subsonic-response", &v["subsonic-response"], &mut xml);
        assert!(xml.starts_with("<subsonic-response xmlns=\"http://subsonic.org/restapi\""), "{xml}");
        assert!(xml.contains("status=\"ok\""));
        assert!(xml.contains("<genres><genre songCount=\"2\">Rock &amp; Roll</genre><genre songCount=\"1\">Jazz</genre></genres>"), "{xml}");
        assert_eq!(md5_hex("sesame" .to_owned().as_str()), "c8dae1c50e092f3d877192fc555b1dcf");
        assert_eq!(index_letter("The Beatles"), "B");
        assert_eq!(index_letter("2Pac"), "#");
    }
}
