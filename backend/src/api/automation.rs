//! Platform Automation & Fleet API (M8):
//! - Feather Flow automation rules
//! - Feather Mesh multi-server pairing & live health ping
//! - Feather Blueprints (versioned declarative server configuration + structural diff)
//! - Migration Center (CasaOS / ZimaOS / Compose read-only dry-run scan & selective stack import).

use std::{collections::BTreeSet, net::SocketAddr, path::PathBuf, time::Duration};

use axum::{
    Json,
    extract::{ConnectInfo, Path, State},
};
use feather_core::migration::scan_migration_source;
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{pulse::emit_event, stacks};
use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    state::AppState,
};

// ---------------------------------------------------------------------------
// 1. Feather Flow Automation Engine
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct FlowRule {
    pub id: i64,
    pub name: String,
    pub trigger_kind: String,
    pub trigger_config: String,
    pub action_kind: String,
    pub action_config: String,
    pub enabled: bool,
    pub last_run_at: Option<i64>,
    pub last_status: String,
    pub last_output: Option<String>,
    pub created_at: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateFlowBody {
    name: String,
    trigger_kind: String,
    #[serde(default = "empty_obj")]
    trigger_config: String,
    action_kind: String,
    #[serde(default = "empty_obj")]
    action_config: String,
}
fn empty_obj() -> String {
    "{}".into()
}

pub async fn list_flows(State(state): State<AppState>, _user: AuthUser) -> ApiResult<Json<Value>> {
    let flows: Vec<FlowRule> = sqlx::query_as(
        "SELECT id, name, trigger_kind, trigger_config, action_kind, action_config,
                enabled != 0 AS enabled, last_run_at, last_status, last_output, created_at
         FROM flow_rules ORDER BY id ASC",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!({ "flows": flows })))
}

pub async fn create_flow(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(body): Json<CreateFlowBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let name = body.name.trim().to_owned();
    if name.is_empty() || name.len() > 64 {
        return Err(AppError::BadRequest("flow name must be 1–64 characters".into()));
    }
    if !matches!(body.trigger_kind.as_str(), "schedule" | "event" | "threshold" | "webhook" | "presence") {
        return Err(AppError::BadRequest("invalid triggerKind".into()));
    }
    if !matches!(
        body.action_kind.as_str(),
        "doctor_diagnose" | "event_log" | "webhook_post" | "backup_trigger" | "prune_metrics" | "wake_on_lan"
    ) {
        return Err(AppError::BadRequest("invalid actionKind".into()));
    }
    let res = sqlx::query(
        "INSERT INTO flow_rules (name, trigger_kind, trigger_config, action_kind, action_config, created_at)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&name)
    .bind(&body.trigger_kind)
    .bind(&body.trigger_config)
    .bind(&body.action_kind)
    .bind(&body.action_config)
    .bind(db::now())
    .execute(&state.db)
    .await
    .map_err(|_| AppError::Conflict(format!("flow `{name}` already exists")))?;

    db::audit(&state.db, Some(&user.username), "flow.created", Some(&name), Some(addr.ip())).await;
    Ok(Json(json!({ "id": res.last_insert_rowid() })))
}

#[derive(Deserialize)]
pub struct ToggleBody {
    enabled: bool,
}

pub async fn toggle_flow(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
    Json(body): Json<ToggleBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let res = sqlx::query("UPDATE flow_rules SET enabled = ? WHERE id = ?")
        .bind(i64::from(body.enabled))
        .bind(id)
        .execute(&state.db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete_flow(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let res = sqlx::query("DELETE FROM flow_rules WHERE id = ?").bind(id).execute(&state.db).await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(Json(json!({ "deleted": true })))
}

pub async fn run_flow(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let row: Option<(String, String, String)> =
        sqlx::query_as("SELECT name, action_kind, action_config FROM flow_rules WHERE id = ?")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
    let Some((name, action_kind, action_config)) = row else {
        return Err(AppError::NotFound);
    };

    let outcome = execute_action(&state, &name, &action_kind, &action_config).await;

    let (status, output) = match &outcome {
        Ok(m) => ("success", m.clone()),
        Err(m) => ("failed", m.clone()),
    };
    let _ = sqlx::query("UPDATE flow_rules SET last_run_at = ?, last_status = ?, last_output = ? WHERE id = ?")
        .bind(db::now())
        .bind(status)
        .bind(&output)
        .bind(id)
        .execute(&state.db)
        .await;
    db::audit(&state.db, Some(&user.username), "flow.run", Some(&format!("{name} ({status})")), Some(addr.ip())).await;
    Ok(Json(json!({ "ok": outcome.is_ok(), "status": status, "output": output })))
}

// ---------------------------------------------------------------------------
// 2. Feather Mesh Multi-Server Pairing
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct MeshPeerPublic {
    pub id: i64,
    pub name: String,
    pub address: String,
    pub fingerprint: String,
    pub role: String,
    pub status: String,
    pub last_seen_at: Option<i64>,
    pub last_version: Option<String>,
    pub created_at: i64,
}

fn host_fingerprint(state: &AppState) -> String {
    let snap = state.telemetry.borrow().clone();
    let mut h = Sha256::new();
    h.update(snap.host.hostname.as_bytes());
    h.update(state.cfg.data_dir.to_string_lossy().as_bytes());
    hex::encode(&h.finalize()[..12])
}

pub async fn list_peers(State(state): State<AppState>, _user: AuthUser) -> ApiResult<Json<Value>> {
    let peers: Vec<MeshPeerPublic> = sqlx::query_as(
        "SELECT id, name, address, fingerprint, role, status, last_seen_at, last_version, created_at
         FROM mesh_peers ORDER BY id ASC",
    )
    .fetch_all(&state.db)
    .await?;
    let snap = state.telemetry.borrow().clone();
    Ok(Json(json!({
        "selfNode": {
            "hostname": snap.host.hostname,
            "fingerprint": host_fingerprint(&state),
            "version": env!("CARGO_PKG_VERSION"),
        },
        "peers": peers,
    })))
}

pub async fn create_pairing_bundle(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let mut raw = [0u8; 16];
    OsRng.fill_bytes(&mut raw);
    let snap = state.telemetry.borrow().clone();
    Ok(Json(json!({
        "hostname": snap.host.hostname,
        "fingerprint": host_fingerprint(&state),
        "pairingToken": format!("fmesh_{}", hex::encode(raw)),
        "port": state.cfg.http_bind.port(),
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddPeerBody {
    name: String,
    address: String,
    fingerprint: String,
    #[serde(default = "default_peer")]
    role: String,
    api_token: Option<String>,
}
fn default_peer() -> String {
    "peer".into()
}

pub async fn add_peer(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(body): Json<AddPeerBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let name = body.name.trim().to_owned();
    let address = body.address.trim().trim_end_matches('/').to_owned();
    if name.is_empty() || name.len() > 64 {
        return Err(AppError::BadRequest("peer name must be 1–64 characters".into()));
    }
    if !address.starts_with("http://") && !address.starts_with("https://") {
        return Err(AppError::BadRequest("peer address must start with http:// or https://".into()));
    }
    if !matches!(body.role.as_str(), "peer" | "backup_target" | "replica") {
        return Err(AppError::BadRequest("role must be peer, backup_target, or replica".into()));
    }
    let fp = body.fingerprint.trim().to_owned();
    if fp.len() < 8 || fp.len() > 128 {
        return Err(AppError::BadRequest("peer fingerprint must be 8–128 characters".into()));
    }

    let sealed_tok = match body.api_token.as_deref().filter(|s| !s.is_empty()) {
        Some(t) => Some(state.keys.seal_secret(t).map_err(|e| AppError::Internal(anyhow::anyhow!(e)))?),
        None => None,
    };
    let res = sqlx::query(
        "INSERT INTO mesh_peers (name, address, fingerprint, role, api_token, status, created_at)
         VALUES (?, ?, ?, ?, ?, 'paired', ?)",
    )
    .bind(&name)
    .bind(&address)
    .bind(&fp)
    .bind(&body.role)
    .bind(sealed_tok.as_deref())
    .bind(db::now())
    .execute(&state.db)
    .await
    .map_err(|_| AppError::Conflict(format!("mesh peer `{name}` already exists")))?;

    db::audit(&state.db, Some(&user.username), "mesh.peer_paired", Some(&name), Some(addr.ip())).await;
    Ok(Json(json!({ "id": res.last_insert_rowid() })))
}

pub async fn ping_peer(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let row: Option<(String,)> = sqlx::query_as("SELECT address FROM mesh_peers WHERE id = ?")
        .bind(id)
        .fetch_optional(&state.db)
        .await?;
    let Some((address,)) = row else {
        return Err(AppError::NotFound);
    };
    let url = format!("{address}/api/v1/health");
    let now = db::now();
    match state.http.get(&url).timeout(Duration::from_secs(5)).send().await {
        Ok(resp) if resp.status().is_success() => {
            let text = resp.text().await.unwrap_or_default();
            let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            let version = v.get("version").and_then(Value::as_str).map(str::to_owned);
            let _ = sqlx::query("UPDATE mesh_peers SET status = 'online', last_seen_at = ?, last_version = ? WHERE id = ?")
                .bind(now)
                .bind(&version)
                .bind(id)
                .execute(&state.db)
                .await;
            Ok(Json(json!({ "online": true, "version": version })))
        }
        Ok(resp) => {
            let _ = sqlx::query("UPDATE mesh_peers SET status = 'unreachable' WHERE id = ?")
                .bind(id)
                .execute(&state.db)
                .await;
            Ok(Json(json!({ "online": false, "error": format!("HTTP {}", resp.status()) })))
        }
        Err(err) => {
            let _ = sqlx::query("UPDATE mesh_peers SET status = 'unreachable' WHERE id = ?")
                .bind(id)
                .execute(&state.db)
                .await;
            Ok(Json(json!({ "online": false, "error": err.to_string() })))
        }
    }
}

pub async fn delete_peer(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let res = sqlx::query("DELETE FROM mesh_peers WHERE id = ?").bind(id).execute(&state.db).await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(Json(json!({ "deleted": true })))
}

// ---------------------------------------------------------------------------
// 3. Feather Blueprints (Declarative Living Config + Structural Diff)
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct BlueprintSummary {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub created_by: Option<String>,
    pub created_at: i64,
}

async fn capture_live_blueprint(state: &AppState) -> Value {
    let settings: Vec<(String, String)> = sqlx::query_as("SELECT key, value FROM settings ORDER BY key")
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();
    let shares: Vec<(String, String)> = sqlx::query_as("SELECT name, path FROM shares ORDER BY name")
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();
    let proxy_routes: Vec<(String, String)> = sqlx::query_as("SELECT domain, upstream FROM proxy_routes ORDER BY domain")
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();
    let backup_jobs: Vec<(String, String)> = sqlx::query_as("SELECT name, schedule FROM backup_jobs ORDER BY name")
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();
    let flows: Vec<(String, String, String)> =
        sqlx::query_as("SELECT name, trigger_kind, action_kind FROM flow_rules ORDER BY name")
            .fetch_all(&state.db)
            .await
            .unwrap_or_default();
    let vms: Vec<(String, i64, i64)> = sqlx::query_as("SELECT name, vcpus, memory_mb FROM vms ORDER BY name")
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();

    let mut stack_names = Vec::new();
    if let Ok(rd) = std::fs::read_dir(state.cfg.stacks_dir()) {
        for e in rd.flatten() {
            if e.path().join("docker-compose.yml").is_file() {
                stack_names.push(e.file_name().to_string_lossy().into_owned());
            }
        }
    }
    stack_names.sort();

    json!({
        "format": "feather-blueprint",
        "version": 1,
        "featherVersion": env!("CARGO_PKG_VERSION"),
        "capturedAt": db::now(),
        "stacks": stack_names,
        "shares": shares.into_iter().map(|(n, p)| json!({ "name": n, "path": p })).collect::<Vec<_>>(),
        "proxyRoutes": proxy_routes.into_iter().map(|(d, u)| json!({ "domain": d, "upstream": u })).collect::<Vec<_>>(),
        "backupJobs": backup_jobs.into_iter().map(|(n, s)| json!({ "name": n, "schedule": s })).collect::<Vec<_>>(),
        "flows": flows.into_iter().map(|(n, t, a)| json!({ "name": n, "trigger": t, "action": a })).collect::<Vec<_>>(),
        "vms": vms.into_iter().map(|(n, c, m)| json!({ "name": n, "vcpus": c, "memoryMb": m })).collect::<Vec<_>>(),
        "settingsCount": settings.len(),
    })
}

pub async fn list_blueprints(State(state): State<AppState>, _user: AuthUser) -> ApiResult<Json<Value>> {
    let blueprints: Vec<BlueprintSummary> = sqlx::query_as(
        "SELECT id, name, description, created_by, created_at FROM blueprints ORDER BY id DESC LIMIT 30",
    )
    .fetch_all(&state.db)
    .await?;
    let live = capture_live_blueprint(&state).await;
    Ok(Json(json!({ "live": live, "blueprints": blueprints })))
}

#[derive(Deserialize)]
pub struct ExportBlueprintBody {
    name: String,
    description: Option<String>,
}

pub async fn create_blueprint(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(body): Json<ExportBlueprintBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let name = body.name.trim().to_owned();
    if name.is_empty() || name.len() > 64 {
        return Err(AppError::BadRequest("blueprint name must be 1–64 characters".into()));
    }
    let live = capture_live_blueprint(&state).await;
    let json_text = serde_json::to_string_pretty(&live).map_err(|e| AppError::Internal(e.into()))?;
    let res = sqlx::query(
        "INSERT INTO blueprints (name, description, blueprint_json, created_by, created_at) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&name)
    .bind(body.description.as_deref().filter(|s| !s.is_empty()))
    .bind(&json_text)
    .bind(&user.username)
    .bind(db::now())
    .execute(&state.db)
    .await?;

    db::audit(&state.db, Some(&user.username), "blueprint.saved", Some(&name), Some(addr.ip())).await;
    Ok(Json(json!({ "id": res.last_insert_rowid(), "blueprint": live })))
}

pub async fn diff_blueprint(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT name, blueprint_json FROM blueprints WHERE id = ?")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
    let Some((name, raw)) = row else {
        return Err(AppError::NotFound);
    };
    let saved: Value = serde_json::from_str(&raw).map_err(|e| AppError::Internal(e.into()))?;
    let live = capture_live_blueprint(&state).await;

    let mut changes = Vec::new();
    for key in ["stacks", "shares", "proxyRoutes", "backupJobs", "flows", "vms"] {
        let s_set = extract_names(saved.get(key));
        let l_set = extract_names(live.get(key));
        for added in l_set.difference(&s_set) {
            changes.push(json!({ "section": key, "change": "added_in_live", "item": added }));
        }
        for removed in s_set.difference(&l_set) {
            changes.push(json!({ "section": key, "change": "missing_in_live", "item": removed }));
        }
    }
    Ok(Json(json!({
        "blueprintName": name,
        "inSync": changes.is_empty(),
        "changes": changes,
        "saved": saved,
    })))
}

fn extract_names(val: Option<&Value>) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if let Some(arr) = val.and_then(Value::as_array) {
        for item in arr {
            if let Some(s) = item.as_str() {
                out.insert(s.to_owned());
            } else if let Some(s) = item.get("name").or_else(|| item.get("domain")).and_then(Value::as_str) {
                out.insert(s.to_owned());
            }
        }
    }
    out
}

pub async fn delete_blueprint(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let res = sqlx::query("DELETE FROM blueprints WHERE id = ?").bind(id).execute(&state.db).await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(Json(json!({ "deleted": true })))
}

// ---------------------------------------------------------------------------
// 4. Migration Center (CasaOS / ZimaOS Dry-Run Scan & Import)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationScanBody {
    source_path: String,
    #[serde(default = "default_casaos")]
    platform: String,
}
fn default_casaos() -> String {
    "casaos".into()
}

pub async fn migration_scan(
    user: AuthUser,
    Json(body): Json<MigrationScanBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let root = PathBuf::from(body.source_path.trim());
    let plan = scan_migration_source(&root, &body.platform)?;
    Ok(Json(serde_json::to_value(plan).map_err(|e| AppError::Internal(e.into()))?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationImportBody {
    source_path: String,
    #[serde(default = "default_casaos")]
    platform: String,
    app_names: Vec<String>,
    /// Also recreate the old server's Samba shares.
    #[serde(default)]
    include_shares: bool,
}

pub async fn migration_apply(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(body): Json<MigrationImportBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let root = PathBuf::from(body.source_path.trim());
    let plan = scan_migration_source(&root, &body.platform)?;
    let wanted: BTreeSet<String> = body.app_names.into_iter().map(|s| s.to_ascii_lowercase()).collect();

    let mut imported = Vec::new();
    let mut skipped = Vec::new();
    // Samba shares from the old server (skipping names that already exist here).
    let mut shares_added = Vec::new();
    if body.include_shares {
        for (name, path, read_only) in &plan.shares {
            if !std::path::Path::new(path).is_dir() {
                skipped.push(json!({ "name": format!("share {name}"), "reason": format!("{path} doesn't exist here yet; copy the data first") }));
                continue;
            }
            let done = sqlx::query(
                "INSERT OR IGNORE INTO shares (name, path, comment, smb, nfs, read_only, guest, smb_users, nfs_clients, created_at)
                 VALUES (?, ?, 'Moved from the old server', 1, 0, ?, 0, '[]', '', ?)",
            )
            .bind(name)
            .bind(path)
            .bind(read_only)
            .bind(db::now())
            .execute(&state.db)
            .await?;
            if done.rows_affected() > 0 {
                shares_added.push(name.clone());
            }
        }
        if !shares_added.is_empty() {
            let _ = super::shares::apply_all(&state).await;
        }
    }
    for app in plan.apps {
        if !wanted.is_empty() && !wanted.contains(&app.name) {
            continue;
        }
        if !stacks::valid_stack_name(&app.name) {
            skipped.push(json!({ "name": app.name, "reason": "invalid stack name" }));
            continue;
        }
        let loc = stacks::managed_location(&state, &app.name);
        if let Err(err) = stacks::write_compose(&loc, &app.compose_yaml).await {
            skipped.push(json!({ "name": app.name, "reason": err.to_string() }));
            continue;
        }
        let data = state.cfg.apps_data_dir.join(&app.name);
        if feather_core::volumes::require(&data,false).is_ok() {
            let _=tokio::fs::create_dir_all(data).await;
        }
        imported.push(app.name);
    }

    db::audit(
        &state.db,
        Some(&user.username),
        "migration.imported",
        Some(&format!("{} ({} app(s))", body.platform, imported.len())),
        Some(addr.ip()),
    )
    .await;
    Ok(Json(json!({ "imported": imported, "skipped": skipped, "sharesAdded": shares_added })))
}

/// Runs one Flow action. Shared by "Run now", schedules and arrival triggers.
pub async fn execute_action(state: &AppState, name: &str, action_kind: &str, action_config: &str) -> Result<String, String> {
    match action_kind {
        "event_log" => {
            emit_event(state, "info", "flow", &format!("Flow triggered: {name}"), Some(action_config), 0).await;
            Ok(format!("Recorded timeline event for flow `{name}`."))
        }
        "prune_metrics" => {
            let cutoff = db::now() - 86_400;
            let n = sqlx::query("DELETE FROM metrics_samples WHERE ts < ?")
                .bind(cutoff)
                .execute(&state.db)
                .await
                .map(|r| r.rows_affected())
                .unwrap_or(0);
            Ok(format!("Pruned {n} metrics rows older than 24h."))
        }
        "doctor_diagnose" => {
            emit_event(state, "info", "doctor", &format!("Flow `{name}` requested Doctor check"), None, 0).await;
            Ok("Triggered Feather Doctor health check.".into())
        }
        "webhook_post" => {
            let cfg: Value = serde_json::from_str(action_config).unwrap_or_else(|_| json!({}));
            let url = cfg.get("url").and_then(Value::as_str).unwrap_or("").trim();
            if !url.starts_with("http://") && !url.starts_with("https://") {
                Err("actionConfig.url must be an http:// or https:// URL".into())
            } else {
                let body = json!({ "source": "feather-flow", "flow": name, "ts": db::now() }).to_string();
                match state
                    .http
                    .post(url)
                    .timeout(Duration::from_secs(10))
                    .header("Content-Type", "application/json")
                    .body(body)
                    .send()
                    .await
                {
                    Ok(r) if r.status().is_success() => Ok(format!("Webhook HTTP {}", r.status())),
                    Ok(r) => Err(format!("Webhook HTTP {}", r.status())),
                    Err(e) => Err(e.to_string()),
                }
            }
        }
        "backup_trigger" => {
            // Every enabled backup job, or the ones listed in actionConfig.jobIds.
            let cfg: Value = serde_json::from_str(action_config).unwrap_or_else(|_| json!({}));
            let wanted: Vec<i64> = cfg.get("jobIds").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_i64).collect()).unwrap_or_default();
            let jobs: Vec<i64> = sqlx::query_scalar("SELECT id FROM backup_jobs WHERE enabled = 1").fetch_all(&state.db).await.unwrap_or_default();
            let mut started = 0;
            for id in jobs.into_iter().filter(|j| wanted.is_empty() || wanted.contains(j)) {
                if super::backups::start_backup(state, id, "feather-flow", false).await.is_ok() {
                    started += 1;
                }
            }
            Ok(format!("Started {started} backup job(s)."))
        }
        "wake_on_lan" => {
            let cfg: Value = serde_json::from_str(action_config).unwrap_or_else(|_| json!({}));
            let mac = cfg.get("mac").and_then(Value::as_str).unwrap_or("");
            wake_on_lan(mac).await.map(|_| format!("Sent a wake-up packet to {mac}."))
        }
        _ => Err("unsupported action".into()),
    }
}

/// Wake-on-LAN magic packet (6 × 0xFF, then the MAC 16 times) to the LAN broadcast address.
pub async fn wake_on_lan(mac: &str) -> Result<(), String> {
    let bytes: Vec<u8> = mac.split([':', '-']).filter_map(|p| u8::from_str_radix(p, 16).ok()).collect();
    if bytes.len() != 6 {
        return Err("actionConfig.mac must look like AA:BB:CC:DD:EE:FF".into());
    }
    let mut packet = vec![0xFFu8; 6];
    for _ in 0..16 {
        packet.extend_from_slice(&bytes);
    }
    let sock = tokio::net::UdpSocket::bind("0.0.0.0:0").await.map_err(|e| e.to_string())?;
    sock.set_broadcast(true).map_err(|e| e.to_string())?;
    sock.send_to(&packet, "255.255.255.255:9").await.map_err(|e| e.to_string())?;
    Ok(())
}
