//! App Store: catalog sources, browsing, custom templates and one-click install.

use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
};

use argon2::password_hash::rand_core::{OsRng, RngCore};
use axum::{
    Json,
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderValue, StatusCode, header},
    response::Response,
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;

use super::{
    docker,
    stacks::{self, StackLocation},
};
use crate::{
    auth::AuthUser,
    catalog::{self, CatalogApp, FormField},
    compose::{self, AppMeta},
    db,
    error::{ApiResult, AppError},
    state::AppState,
};

/// `source_id` used for templates written by users.
const CUSTOM_SOURCE: i64 = 0;
const MAX_CATALOG_DOWNLOAD: u64 = 300 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Sources
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    id: i64,
    name: String,
    url: String,
    format: Option<String>,
    app_count: i64,
    last_synced_at: Option<i64>,
    last_error: Option<String>,
}

async fn load_source(state: &AppState, id: i64) -> ApiResult<Source> {
    sqlx::query_as(
        "SELECT id, name, url, format, app_count, last_synced_at, last_error FROM store_sources WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NotFound)
}

/// `GET /api/store/sources`
pub async fn sources(_user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<Vec<Source>>> {
    let rows = sqlx::query_as(
        "SELECT id, name, url, format, app_count, last_synced_at, last_error FROM store_sources ORDER BY name",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
pub struct NewSource {
    name: String,
    url: String,
}

/// `POST /api/store/sources` — add a catalog and sync it right away.
/// `url` is an `https://` zip archive or an absolute directory on the server.
pub async fn add_source(
    user: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<NewSource>,
) -> ApiResult<(StatusCode, Json<Source>)> {
    user.require_admin()?;
    let name = body.name.trim();
    let url = body.url.trim();
    if name.is_empty() || name.len() > 80 {
        return Err(AppError::BadRequest("give the catalog a name (up to 80 characters)".into()));
    }
    let is_remote = url.starts_with("https://") || url.starts_with("http://");
    if !is_remote && !PathBuf::from(url).is_absolute() {
        return Err(AppError::BadRequest(
            "the catalog must be an http(s) URL to a zip archive or an absolute folder path".into(),
        ));
    }
    let result = sqlx::query("INSERT INTO store_sources (name, url, created_at,retry_at) VALUES (?, ?, ?,0)")
        .bind(name)
        .bind(url)
        .bind(db::now())
        .execute(&state.db)
        .await;
    let id = match result {
        Ok(r) => r.last_insert_rowid(),
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
            return Err(AppError::Conflict("this catalog has already been added".into()));
        }
        Err(e) => return Err(e.into()),
    };
    db::audit(&state.db, Some(&user.username), "store.source_add", Some(url), None).await;
    sync_source(&state, id).await;
    Ok((StatusCode::CREATED, Json(load_source(&state, id).await?)))
}

/// `POST /api/store/sources/{id}/sync`
pub async fn sync(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Source>> {
    user.require_admin()?;
    load_source(&state, id).await?;
    sync_source(&state, id).await;
    Ok(Json(load_source(&state, id).await?))
}

/// `DELETE /api/store/sources/{id}` — installed apps are not affected.
pub async fn remove_source(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<StatusCode> {
    user.require_admin()?;
    let source = load_source(&state, id).await?;
    let mut tx = state.db.begin().await?;
    sqlx::query("DELETE FROM store_apps WHERE source_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM store_sources WHERE id = ?").bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    tokio::fs::remove_dir_all(state.cfg.store_dir().join(id.to_string())).await.ok();
    db::audit(&state.db, Some(&user.username), "store.source_remove", Some(&source.url), None).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Retry each failed source independently. A crash leaves its slot due.
pub fn spawn_screenshot_refresh(state: AppState) {
    tokio::spawn(async move {
        use std::time::Duration;
        tokio::time::sleep(Duration::from_secs(20)).await;
        if let Err(err) = seed_refresh(&state.db).await {
            tracing::warn!(%err,"catalog refresh initialization failed");
        }
        loop {
            let ids = sqlx::query_scalar::<_,i64>(
                "SELECT id FROM store_sources WHERE retry_at<=? ORDER BY retry_at,id LIMIT 8")
                .bind(db::now()).fetch_all(&state.db).await.unwrap_or_default();
            futures_util::stream::iter(ids).for_each_concurrent(2, |id| sync_source(&state,id)).await;
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    });
}

async fn seed_refresh(pool: &sqlx::SqlitePool) -> Result<(),sqlx::Error> {
    let mut tx = pool.begin().await?;
    if sqlx::query("INSERT OR IGNORE INTO settings(key,value) VALUES ('store_screenshots_v1','1')")
        .execute(&mut *tx).await?.rows_affected() == 1 {
        sqlx::query("UPDATE store_sources SET retry_at=0 WHERE retry_at IS NULL AND created_at<?")
            .bind(db::now()-20).execute(&mut *tx).await?;
    }
    tx.commit().await
}

async fn sync_source(state: &AppState,id: i64) {
    let Ok(_guard) = state.lock_stack(&format!("__catalog_{id}")) else {return};
    let Ok(source) = load_source(state,id).await else {return};
    if let Err(err) = sqlx::query("UPDATE store_sources SET retry_at=? WHERE id=?")
        .bind(db::now()+120).bind(id).execute(&state.db).await {
        tracing::warn!(%err,"could not claim catalog refresh");
        return;
    }
    if let Err(message) = fetch_and_index(state,&source).await {
        tracing::warn!(source=id,%message,"catalog sync failed");
        // Keep the last successful timestamp, index and bundled files together.
        if let Err(err) = sqlx::query("UPDATE store_sources SET last_error=?,
            retry_at=?+MIN(21600,60*(1 << MIN(failures,9))), failures=MIN(failures+1,10) WHERE id=?")
            .bind(message).bind(db::now()).bind(id).execute(&state.db).await {
            tracing::error!(%err,"cannot record catalog failure");
        }
    }
}

async fn fetch_and_index(state: &AppState, source: &Source) -> Result<(), String> {
    let store_dir = state.cfg.store_dir();
    tokio::fs::create_dir_all(&store_dir).await.map_err(|e| e.to_string())?;
    let mut generation = "";
    let root = if source.url.starts_with("http://") || source.url.starts_with("https://") {
        let active: String = sqlx::query_scalar("SELECT generation FROM store_sources WHERE id=?")
            .bind(source.id).fetch_one(&state.db).await.map_err(|e|e.to_string())?;
        generation = if active=="slot-a" {"slot-b"} else {"slot-a"};
        let archive = store_dir.join(format!("{}.zip.part", source.id));
        let staging = store_dir.join(source.id.to_string()).join(generation);
        if staging.exists() {
            tokio::fs::remove_dir_all(&staging).await.map_err(|e|e.to_string())?;
        }
        let result = download(state,&source.url,&archive).await;
        if let Err(err) = result {
            let _=tokio::fs::remove_file(&archive).await;
            return Err(err)
        }
        let (zip,dest)=(archive.clone(),staging.clone());
        let extracted = tokio::task::spawn_blocking(move || catalog::extract_zip(&zip,&dest))
            .await.map_err(|e|e.to_string())?;
        let _=tokio::fs::remove_file(archive).await;
        extracted?;
        staging
    } else {
        let path=PathBuf::from(&source.url);
        if !path.is_dir() {return Err(format!("{} is not a folder on this server",path.display()))}
        path
    };
    let scanned = tokio::task::spawn_blocking(move || catalog::scan(&root))
        .await.map_err(|e|e.to_string())?;
    if scanned.apps.is_empty() {
        return Err("no CasaOS or Runtipi apps were found in this catalog".into());
    }
    let now=db::now();
    let mut tx=state.db.begin().await.map_err(|e|e.to_string())?;
    let changed = sqlx::query("UPDATE store_sources SET generation=?,format=?,app_count=?,last_synced_at=?,
            last_error=NULL,retry_at=NULL,failures=0 WHERE id=?")
        .bind(generation).bind(scanned.format).bind(scanned.apps.len() as i64).bind(now).bind(source.id)
        .execute(&mut *tx).await.map_err(|e|e.to_string())?;
    if changed.rows_affected() == 0 {return Err("catalog removed during refresh".into())}
    sqlx::query("DELETE FROM store_apps WHERE source_id=?").bind(source.id)
        .execute(&mut *tx).await.map_err(|e|e.to_string())?;
    for app in &scanned.apps {
        insert_app(&mut tx,source.id,app,now).await.map_err(|e|e.to_string())?;
    }
    tx.commit().await.map_err(|e|e.to_string())
}

async fn download(state: &AppState, url: &str, dest: &std::path::Path) -> Result<(), String> {
    let response = state
        .http
        .get(url)
        .timeout(std::time::Duration::from_secs(45))
        .send()
        .await
        .map_err(|e| format!("download failed: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("download failed: HTTP {}", response.status()));
    }
    let mut file = tokio::fs::File::create(dest).await.map_err(|e| e.to_string())?;
    let mut stream = response.bytes_stream();
    let mut total = 0u64;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("download interrupted: {e}"))?;
        total += chunk.len() as u64;
        if total > MAX_CATALOG_DOWNLOAD {
            return Err("the catalog archive is larger than 300 MB".into());
        }
        feather_core::durable::reserve(dest,chunk.len() as u64).map_err(|e|e.to_string())?;
        file.write_all(&chunk).await.map_err(|e| e.to_string())?;
    }
    file.flush().await.map_err(|e| e.to_string())?;
    Ok(())
}

async fn insert_app(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    source_id: i64,
    app: &CatalogApp,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT OR REPLACE INTO store_apps (source_id, app_id, format, title, tagline, description, category,
            icon, icon_file, author, version, port, scheme, path, architectures, form_fields, compose, updated_at, screenshots)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(source_id)
    .bind(&app.app_id)
    .bind(app.format)
    .bind(&app.title)
    .bind(&app.tagline)
    .bind(&app.description)
    .bind(&app.category)
    .bind(&app.icon)
    .bind(&app.icon_file)
    .bind(&app.author)
    .bind(&app.version)
    .bind(app.port.map(i64::from))
    .bind(&app.scheme)
    .bind(&app.path)
    .bind(serde_json::to_string(&app.architectures).unwrap_or_else(|_| "[]".into()))
    .bind(serde_json::to_string(&app.form_fields).unwrap_or_else(|_| "[]".into()))
    .bind(&app.compose)
    .bind(now)
    .bind(serde_json::to_string(&app.screenshots).unwrap_or_else(|_| "[]".into()))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Browsing
// ---------------------------------------------------------------------------

#[derive(sqlx::FromRow)]
struct AppRow {
    source_id: i64,
    app_id: String,
    format: String,
    title: String,
    tagline: String,
    description: String,
    category: String,
    icon: Option<String>,
    icon_file: Option<String>,
    author: Option<String>,
    version: Option<String>,
    port: Option<i64>,
    scheme: Option<String>,
    path: Option<String>,
    architectures: String,
    form_fields: String,
    compose: String,
    source_name: Option<String>,
    screenshots: String,
}

const APP_COLUMNS: &str = "a.source_id, a.app_id, a.format, a.title, a.tagline, a.description, a.category,
    a.icon, a.icon_file, a.author, a.version, a.port, a.scheme, a.path, a.architectures, a.form_fields,
    a.compose, s.name AS source_name, a.screenshots";

impl AppRow {
    fn icon_url(&self) -> Option<String> {
        if self.icon_file.is_some() {
            Some(format!("/api/store/icon/{}/{}", self.source_id, self.app_id))
        } else {
            self.icon.clone()
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreApp {
    source: i64,
    source_name: String,
    app_id: String,
    format: String,
    title: String,
    tagline: String,
    category: String,
    icon: Option<String>,
    port: Option<i64>,
    architectures: Vec<String>,
}

#[derive(Deserialize)]
pub struct AppsQuery {
    q: Option<String>,
    category: Option<String>,
}

/// `GET /api/store/apps?q=&category=`
pub async fn apps(
    _user: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<AppsQuery>,
) -> ApiResult<Json<Vec<StoreApp>>> {
    let pattern = format!("%{}%", query.q.unwrap_or_default().trim().replace(['%', '_'], ""));
    let category = query.category.filter(|c| !c.is_empty() && c != "All");
    let rows: Vec<AppRow> = sqlx::query_as(&format!(
        "SELECT {APP_COLUMNS} FROM store_apps a LEFT JOIN store_sources s ON s.id = a.source_id
         WHERE (a.title LIKE ?1 OR a.tagline LIKE ?1 OR a.app_id LIKE ?1)
           AND (?2 IS NULL OR a.category = ?2 COLLATE NOCASE)
         ORDER BY a.title COLLATE NOCASE, a.source_id"
    ))
    .bind(&pattern)
    .bind(&category)
    .fetch_all(&state.db)
    .await?;

    Ok(Json(
        rows.into_iter()
            .map(|r| StoreApp {
                icon: r.icon_url(),
                source: r.source_id,
                source_name: r.source_name.clone().unwrap_or_else(|| "Custom".into()),
                app_id: r.app_id,
                format: r.format,
                title: r.title,
                tagline: r.tagline,
                category: r.category,
                port: r.port,
                architectures: serde_json::from_str(&r.architectures).unwrap_or_default(),
            })
            .collect(),
    ))
}

async fn load_app(state: &AppState, source: i64, app_id: &str) -> ApiResult<AppRow> {
    sqlx::query_as(&format!(
        "SELECT {APP_COLUMNS} FROM store_apps a LEFT JOIN store_sources s ON s.id = a.source_id
         WHERE a.source_id = ? AND a.app_id = ?"
    ))
    .bind(source)
    .bind(app_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NotFound)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreAppDetail {
    #[serde(flatten)]
    summary: StoreApp,
    description: String,
    author: Option<String>,
    version: Option<String>,
    scheme: Option<String>,
    path: Option<String>,
    form_fields: Vec<FormField>,
    compose: String,
    /// Suggested stack name for installing it.
    suggested_name: String,
    screenshots: Vec<String>,
}

/// `GET /api/store/apps/{source}/{app}`
pub async fn app_detail(
    _user: AuthUser,
    State(state): State<AppState>,
    Path((source, app_id)): Path<(i64, String)>,
) -> ApiResult<Json<StoreAppDetail>> {
    let row = load_app(&state, source, &app_id).await?;
    let suggested_name = free_stack_name(&state, &catalog::slug(&row.app_id)).await;
    Ok(Json(StoreAppDetail {
        summary: StoreApp {
            icon: row.icon_url(),
            source: row.source_id,
            source_name: row.source_name.clone().unwrap_or_else(|| "Custom".into()),
            app_id: row.app_id.clone(),
            format: row.format.clone(),
            title: row.title.clone(),
            tagline: row.tagline.clone(),
            category: row.category.clone(),
            port: row.port,
            architectures: serde_json::from_str(&row.architectures).unwrap_or_default(),
        },
        description: row.description,
        author: row.author,
        version: row.version,
        scheme: row.scheme,
        path: row.path,
        form_fields: serde_json::from_str(&row.form_fields).unwrap_or_default(),
        compose: row.compose,
        suggested_name,
        screenshots: serde_json::from_str(&row.screenshots).unwrap_or_default(),
    }))
}

/// `GET /api/store/icon/{source}/{app}` — icon bundled in a catalog archive.
pub async fn icon(
    _user: AuthUser,
    State(state): State<AppState>,
    Path((source, app_id)): Path<(i64, String)>,
) -> ApiResult<Response> {
    let row = load_app(&state, source, &app_id).await?;
    let relative = row.icon_file.ok_or(AppError::NotFound)?;
    let generation: String = sqlx::query_scalar("SELECT generation FROM store_sources WHERE id=?")
        .bind(source).fetch_one(&state.db).await?;
    let base = state.cfg.store_dir().join(source.to_string()).join(generation);
    let path = base.join(&relative);
    if relative.contains("..") || !path.starts_with(&base) {
        return Err(AppError::NotFound);
    }
    let bytes = tokio::fs::read(&path).await.map_err(|_| AppError::NotFound)?;
    let mime = mime_guess::from_path(&path).first_or_octet_stream();
    let mut response = Response::new(Body::from(bytes));
    if let Ok(value) = HeaderValue::from_str(mime.as_ref()) {
        response.headers_mut().insert(header::CONTENT_TYPE, value);
    }
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=86400"));
    Ok(response)
}

// ---------------------------------------------------------------------------
// Custom templates
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewTemplate {
    title: String,
    #[serde(default)]
    tagline: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    port: Option<u16>,
    compose: String,
}

/// `POST /api/store/templates` — save a compose file as a reusable template.
pub async fn add_template(
    user: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<NewTemplate>,
) -> ApiResult<(StatusCode, Json<StoreApp>)> {
    user.require_admin()?;
    let title = body.title.trim();
    let app_id = catalog::slug(title);
    if app_id.is_empty() {
        return Err(AppError::BadRequest("give the template a name".into()));
    }
    let report = stacks::validate_text(&state, &body.compose, &stacks::base_vars(&state, &app_id));
    if !report.valid {
        return Err(AppError::BadRequest(report.errors.join("; ")));
    }
    let app = CatalogApp {
        app_id: app_id.clone(),
        format: "compose",
        title: title.to_owned(),
        tagline: body.tagline.trim().to_owned(),
        description: body.description.trim().to_owned(),
        category: body.category.filter(|c| !c.trim().is_empty()).unwrap_or_else(|| "Custom".into()),
        icon: body.icon.filter(|i| i.starts_with("https://") || i.starts_with("http://")),
        icon_file: None,
        author: Some(user.username.clone()),
        version: None,
        port: body.port,
        scheme: Some("http".into()),
        path: None,
        architectures: Vec::new(),
        form_fields: Vec::new(),
        compose: body.compose,
        screenshots: Vec::new(),
    };
    let mut tx = state.db.begin().await?;
    insert_app(&mut tx, CUSTOM_SOURCE, &app, db::now()).await?;
    tx.commit().await?;
    db::audit(&state.db, Some(&user.username), "store.template_add", Some(&app_id), None).await;
    Ok((
        StatusCode::CREATED,
        Json(StoreApp {
            source: CUSTOM_SOURCE,
            source_name: "Custom".into(),
            app_id,
            format: app.format.into(),
            title: app.title,
            tagline: app.tagline,
            category: app.category,
            icon: app.icon,
            port: app.port.map(i64::from),
            architectures: Vec::new(),
        }),
    ))
}

/// `DELETE /api/store/templates/{app}`
pub async fn remove_template(
    user: AuthUser,
    State(state): State<AppState>,
    Path(app_id): Path<String>,
) -> ApiResult<StatusCode> {
    user.require_admin()?;
    let result = sqlx::query("DELETE FROM store_apps WHERE source_id = ? AND app_id = ?")
        .bind(CUSTOM_SOURCE)
        .bind(&app_id)
        .execute(&state.db)
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Install
// ---------------------------------------------------------------------------

async fn stack_exists(state: &AppState, name: &str, containers: &[docker::ContainerInfo]) -> bool {
    stacks::managed_location(state, name).file.is_file()
        || containers.iter().any(|c| c.project.as_deref() == Some(name))
}

/// `name`, or `name-2`, `name-3`, … whichever is free.
async fn free_stack_name(state: &AppState, name: &str) -> String {
    let containers = match state.docker() {
        Ok(d) => docker::list_containers(d).await.unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    let base = if stacks::valid_stack_name(name) { name.to_owned() } else { "app".to_owned() };
    for n in 1..100 {
        let candidate = if n == 1 { base.clone() } else { format!("{base}-{n}") };
        if !stack_exists(state, &candidate, &containers).await {
            return candidate;
        }
    }
    base
}

fn random_secret(len: usize) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
    let mut bytes = vec![0u8; len];
    OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| ALPHABET[*b as usize % ALPHABET.len()] as char).collect()
}

fn server_ip(state: &AppState) -> String {
    let snapshot = state.telemetry.borrow();
    let network = &snapshot.network;
    network
        .interfaces
        .iter()
        .find(|i| Some(&i.name) == network.primary.as_ref())
        .and_then(|i| i.addresses.iter().find(|a| a.contains('.')).cloned())
        .unwrap_or_else(|| "127.0.0.1".into())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallRequest {
    source: i64,
    app_id: String,
    /// Stack name; defaults to a free name derived from the app id.
    name: Option<String>,
    /// Values for the template's form fields.
    #[serde(default)]
    env: HashMap<String, String>,
    /// Host port for Runtipi templates (`APP_PORT`).
    port: Option<u16>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallResponse {
    stack: String,
    warnings: Vec<String>,
}

/// `POST /api/store/install` — renders the template into a new stack. The
/// client then starts it with `GET /api/stacks/{stack}/run?action=up` to
/// stream progress.
pub async fn install(
    user: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<InstallRequest>,
) -> ApiResult<(StatusCode, Json<InstallResponse>)> {
    user.require_admin()?;
    let row = load_app(&state, body.source, &body.app_id).await?;
    let containers = match state.docker() {
        Ok(d) => docker::list_containers(d).await.unwrap_or_default(),
        Err(_) => Vec::new(),
    };

    let name = match body.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        Some(name) => name.to_owned(),
        None => free_stack_name(&state, &catalog::slug(&row.app_id)).await,
    };
    if !stacks::valid_stack_name(&name) {
        return Err(AppError::BadRequest(
            "app names use lowercase letters, digits, '-' and '_'".into(),
        ));
    }
    if stack_exists(&state, &name, &containers).await {
        return Err(AppError::Conflict(format!("an app named {name} already exists")));
    }

    // Variables written to the stack's .env file.
    let mut env: BTreeMap<String, String> = BTreeMap::new();
    let app_data = state.cfg.apps_data_dir.join(&name).to_string_lossy().into_owned();
    let mut web_port = row.port.and_then(|p| u16::try_from(p).ok());

    if row.format == "runtipi" {
        let port = body.port.or(web_port).ok_or_else(|| AppError::BadRequest("choose a port for this app".into()))?;
        web_port = Some(port);
        let ip = server_ip(&state);
        for (key, value) in [
            ("APP_ID", name.clone()),
            ("APP_PORT", port.to_string()),
            ("APP_DATA_DIR", app_data.clone()),
            ("ROOT_FOLDER_HOST", "/DATA".to_owned()),
            ("STORAGE_PATH", "/DATA".to_owned()),
            ("NETWORK_INTERFACE", "0.0.0.0".to_owned()),
            ("INTERNAL_IP", ip.clone()),
            ("DNS_IP", "9.9.9.9".to_owned()),
            ("APP_DOMAIN", format!("{ip}:{port}")),
            ("APP_HOST", ip.clone()),
            ("APP_PROTOCOL", "http".to_owned()),
            ("LOCAL_DOMAIN", "local".to_owned()),
            ("APP_EXPOSED", "false".to_owned()),
            ("TZ", state.cfg.effective_timezone()),
        ] {
            env.insert(key.to_owned(), value);
        }
    }

    let fields: Vec<FormField> = serde_json::from_str(&row.form_fields).unwrap_or_default();
    for field in &fields {
        let provided = body.env.get(&field.env).map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
        let value = match (provided, field.kind.as_str()) {
            (Some(v), _) => Some(v),
            (None, "random") => Some(random_secret(field.min.unwrap_or(32).clamp(8, 128) as usize)),
            (None, _) => field.default.clone(),
        };
        match value {
            Some(v) => {
                if let Some(max) = field.max {
                    if field.kind != "number" && v.chars().count() > max as usize {
                        return Err(AppError::BadRequest(format!("{} is too long", field.label)));
                    }
                }
                env.insert(field.env.clone(), v);
            }
            None if field.required => {
                return Err(AppError::BadRequest(format!("{} is required", field.label)));
            }
            None => {}
        }
    }
    if body.env.keys().any(|k| !fields.iter().any(|f| &f.env == k)) {
        return Err(AppError::BadRequest("unknown setting for this app".into()));
    }

    // Render the compose file.
    let mut doc = compose::parse(&row.compose).map_err(AppError::BadRequest)?;
    if row.format == "runtipi" {
        compose::strip_runtipi_network(&mut doc);
    }
    compose::scope_container_names(&mut doc, &name);
    let existing = compose::app_meta(&doc);
    let meta = AppMeta {
        title: Some(row.title.clone()),
        icon: row.icon_url(),
        tagline: Some(row.tagline.clone()).filter(|t| !t.is_empty()),
        category: Some(row.category.clone()),
        port: web_port,
        scheme: row.scheme.clone().or(existing.scheme),
        path: row.path.clone().or(existing.path),
        main_service: existing.main_service,
        source: Some(row.source_id.to_string()),
        app_id: Some(row.app_id.clone()),
    };
    compose::set_feather_meta(&mut doc, &meta).map_err(|e| AppError::Internal(anyhow::anyhow!(e)))?;
    let text = compose::to_yaml(&doc).map_err(|e| AppError::Internal(anyhow::anyhow!(e)))?;

    let mut vars = stacks::base_vars(&state, &name);
    vars.extend(env.clone());
    let report = stacks::validate_text(&state, &text, &vars);
    if !report.valid {
        return Err(AppError::BadRequest(report.errors.join("; ")));
    }
    let conflicts = stacks::port_conflicts(&doc, &vars, &containers, &name);
    if !conflicts.is_empty() {
        return Err(AppError::Conflict(format!(
            "{}. {}",
            conflicts.join("; "),
            if row.format == "runtipi" { "Pick another port." } else { "Stop the other app or edit the port after installing." }
        )));
    }

    let loc: StackLocation = stacks::managed_location(&state, &name);
    let _guard = state.lock_stack(&name)?;
    feather_core::volumes::require(std::path::Path::new(&app_data),false)?;
    stacks::write_compose(&loc, &text).await?;
    if !env.is_empty() {
        feather_core::durable::replace(&loc.dir.join(".env"),stacks::render_env_file(&env)?.as_bytes()).await?;
    }
    tokio::fs::create_dir_all(&app_data).await.ok();
    db::audit(
        &state.db,
        Some(&user.username),
        "store.install",
        Some(&format!("{} as {name}", row.title)),
        None,
    )
    .await;

    Ok((
        StatusCode::CREATED,
        Json(InstallResponse {
            stack: name,
            warnings: report.warnings,
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_random_and_sized() {
        let a = random_secret(32);
        let b = random_secret(32);
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
        assert!(a.chars().all(|c| c.is_ascii_alphanumeric()));
    }
}
