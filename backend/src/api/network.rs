//! Networking: interface addressing (systemd-networkd), the Caddy reverse
//! proxy on ports 80/443, and Tailscale / WireGuard remote access.

use std::{
    path::Path as FsPath,
    time::{Duration, Instant},
};

use argon2::password_hash::rand_core::{OsRng, RngCore};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{Html, IntoResponse},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    state::AppState,
    sys,
};

const REVERT_AFTER: Duration = Duration::from_secs(120);
use feather_core::{
    names::{valid_iface, valid_tunnel_name},
    networkd::{InterfaceConfig, file_for, parse as parse_networkd, validate_config},
    protocol::Op,
    wireguard::WIREGUARD_DIR,
};
#[cfg(test)]
use feather_core::networkd::render as render_networkd;

// ---------------------------------------------------------------------------
// Interfaces
// ---------------------------------------------------------------------------

/// A network change waiting for confirmation; reverted automatically otherwise.
pub struct PendingChange {
    token: String,
    iface: String,
    deadline: Instant,
}


async fn service_active(name: &str) -> bool {
    sys::run("systemctl", ["is-active", "--quiet", name], None, sys::SHORT).await.is_ok_and(|o| o.success())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InterfaceInfo {
    name: String,
    mac: String,
    addresses: Vec<String>,
    primary: bool,
    rx_bps: u64,
    tx_bps: u64,
    config: Option<InterfaceConfig>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkOverview {
    /// systemd-networkd, NetworkManager, ifupdown or unknown.
    manager: &'static str,
    editable: bool,
    interfaces: Vec<InterfaceInfo>,
    gateway: Option<String>,
    dns: Vec<String>,
    pending: Option<Value>,
}

/// `GET /api/network`
pub async fn overview(_user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<NetworkOverview>> {
    let manager = if service_active("systemd-networkd").await {
        "systemd-networkd"
    } else if service_active("NetworkManager").await {
        "NetworkManager"
    } else if FsPath::new("/etc/network/interfaces").exists() {
        "ifupdown"
    } else {
        "unknown"
    };

    let snapshot = state.telemetry.borrow().clone();
    let mut interfaces = Vec::new();
    for iface in snapshot.network.interfaces.iter().filter(|i| !i.is_virtual) {
        let config = match tokio::fs::read_to_string(file_for(&iface.name)).await {
            Ok(text) => parse_networkd(&text),
            Err(_) => None,
        };
        interfaces.push(InterfaceInfo {
            primary: snapshot.network.primary.as_deref() == Some(iface.name.as_str()),
            name: iface.name.clone(),
            mac: iface.mac.clone(),
            addresses: iface.addresses.clone(),
            rx_bps: iface.rx_bps,
            tx_bps: iface.tx_bps,
            config,
        });
    }

    let gateway = match sys::run("ip", ["-j", "route", "show", "default"], None, sys::SHORT).await {
        Ok(out) if out.success() => serde_json::from_str::<Value>(&out.stdout)
            .ok()
            .and_then(|v| v.as_array()?.first()?.get("gateway")?.as_str().map(str::to_owned)),
        _ => None,
    };
    let dns = tokio::fs::read_to_string("/run/systemd/resolve/resolv.conf")
        .await
        .or(tokio::fs::read_to_string("/etc/resolv.conf").await)
        .map(|t| {
            t.lines()
                .filter_map(|l| l.strip_prefix("nameserver "))
                .map(|s| s.trim().to_owned())
                .filter(|s| s != "127.0.0.53")
                .collect()
        })
        .unwrap_or_default();

    let pending = state.network_pending.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|p| {
        json!({ "iface": p.iface, "secondsLeft": p.deadline.saturating_duration_since(Instant::now()).as_secs() })
    });

    Ok(Json(NetworkOverview {
        editable: manager == "systemd-networkd",
        manager,
        interfaces,
        gateway,
        dns,
        pending,
    }))
}

/// Put back the configuration the agent saved before the change.
async fn restore(iface: &str) -> ApiResult<()> {
    sys::agent()?.action(Op::NetworkRestore { iface: iface.to_owned() }).await?;
    Ok(())
}

/// `PUT /api/network/interfaces/{name}` — applies immediately and reverts
/// after two minutes unless confirmed, so a wrong address cannot lock you out.
pub async fn configure_interface(
    user: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(cfg): Json<InterfaceConfig>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    if !valid_iface(&name) || !state.telemetry.borrow().network.interfaces.iter().any(|i| i.name == name && !i.is_virtual) {
        return Err(AppError::NotFound);
    }
    if !service_active("systemd-networkd").await {
        return Err(AppError::Unavailable(
            "network settings can only be changed when systemd-networkd manages the network (as on Feather OS installs)".into(),
        ));
    }
    validate_config(&cfg).map_err(AppError::BadRequest)?;
    if state.network_pending.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
        return Err(AppError::Conflict("confirm or wait for the previous network change first".into()));
    }

    // The agent keeps the previous file and restores it itself if the reload fails.
    sys::agent()?.action(Op::NetworkApply { iface: name.clone(), config: cfg.clone() }).await?;

    let mut raw = [0u8; 16];
    OsRng.fill_bytes(&mut raw);
    let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    *state.network_pending.lock().unwrap_or_else(|e| e.into_inner()) = Some(PendingChange {
        token: token.clone(),
        iface: name.clone(),
        deadline: Instant::now() + REVERT_AFTER,
    });
    db::audit(&state.db, Some(&user.username), "network.configure", Some(&format!("{name}: {}", cfg.mode)), None).await;

    let watcher = state.clone();
    let watched = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(REVERT_AFTER).await;
        let pending = {
            let mut slot = watcher.network_pending.lock().unwrap_or_else(|e| e.into_inner());
            match slot.as_ref() {
                Some(p) if p.token == watched => slot.take(),
                _ => None,
            }
        };
        if let Some(p) = pending {
            tracing::warn!(iface = %p.iface, "network change was not confirmed; reverting");
            if let Err(err) = restore(&p.iface).await {
                tracing::error!(error = %err, "could not revert the network change");
            }
            db::audit(&watcher.db, None, "network.reverted", Some(&p.iface), None).await;
        }
    });

    Ok(Json(json!({ "token": token, "revertSeconds": REVERT_AFTER.as_secs() })))
}

#[derive(Deserialize)]
pub struct ConfirmQuery {
    token: String,
}

/// `GET|POST /api/network/confirm?token=` — keeps a pending change. No session
/// is needed: after an address change the browser is on a new origin, and the
/// random token proves the request comes from whoever made the change.
pub async fn confirm(State(state): State<AppState>, Query(query): Query<ConfirmQuery>) -> impl IntoResponse {
    let kept = {
        let mut slot = state.network_pending.lock().unwrap_or_else(|e| e.into_inner());
        match slot.as_ref() {
            Some(p) if p.token == query.token => slot.take(),
            _ => None,
        }
    };
    match kept {
        Some(p) => {
            if let Ok(agent) = sys::agent() {
                if let Err(err) = agent.action(Op::NetworkCommit { iface: p.iface.clone() }).await {
                    tracing::warn!(error = %err, "could not discard the network backup");
                }
            }
            db::audit(&state.db, None, "network.confirmed", Some(&p.iface), None).await;
            (StatusCode::OK, Html("<!doctype html><meta charset=utf-8><title>Feather OS</title><body style=\"font-family:system-ui;padding:3rem\"><h1>Network change kept</h1><p>You can close this tab and sign in again at this address.</p>".to_owned()))
        }
        None => (StatusCode::GONE, Html("<!doctype html><meta charset=utf-8><title>Feather OS</title><body style=\"font-family:system-ui;padding:3rem\"><h1>Nothing to confirm</h1><p>The change was already confirmed or has been reverted.</p>".to_owned())),
    }
}

// ---------------------------------------------------------------------------
// Reverse proxy (Caddy)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ProxyRoute {
    #[serde(default)]
    pub id: i64,
    pub domain: String,
    pub upstream: String,
    #[serde(default = "default_tls")]
    pub tls: String,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn default_tls() -> String {
    "auto".into()
}

fn yes() -> bool {
    true
}

pub fn valid_domain(domain: &str) -> bool {
    let labels: Vec<&str> = domain.split('.').collect();
    domain.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|l| {
            (1..=63).contains(&l.len())
                && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                && !l.starts_with('-')
                && !l.ends_with('-')
        })
}

/// `host:port`, `[v6]:port` — the address Caddy dials on the server.
pub fn valid_upstream(upstream: &str) -> bool {
    let (host, port) = match upstream.rsplit_once(':') {
        Some(parts) => parts,
        None => return false,
    };
    let port_ok = port.parse::<u16>().is_ok_and(|p| p > 0);
    let host_ok = if let Some(v6) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        v6.parse::<std::net::Ipv6Addr>().is_ok()
    } else {
        !host.is_empty() && host.len() <= 253 && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    };
    port_ok && host_ok
}

/// Full Caddy configuration for the given routes. Caddy keeps its admin API
/// on localhost; TLS routes are served on :443 (HTTP redirects to them are
/// added by Caddy on :80), `off` routes are plain HTTP on :80.
pub fn caddy_config(routes: &[ProxyRoute], acme_email: Option<&str>, admin_listen: &str) -> Value {
    let route_json = |r: &ProxyRoute| {
        json!({
            "match": [{ "host": [r.domain.to_ascii_lowercase()] }],
            "handle": [{ "handler": "reverse_proxy", "upstreams": [{ "dial": r.upstream }] }],
            "terminal": true
        })
    };
    let active: Vec<&ProxyRoute> = routes.iter().filter(|r| r.enabled).collect();
    let secure: Vec<Value> = active.iter().filter(|r| r.tls != "off").map(|r| route_json(r)).collect();
    let plain: Vec<Value> = active.iter().filter(|r| r.tls == "off").map(|r| route_json(r)).collect();

    let mut servers = serde_json::Map::new();
    if !secure.is_empty() {
        servers.insert("feather_tls".into(), json!({ "listen": [":443"], "routes": secure }));
    }
    if !secure.is_empty() || !plain.is_empty() {
        servers.insert("feather_http".into(), json!({ "listen": [":80"], "routes": plain }));
    }

    let mut policies = Vec::new();
    let internal: Vec<String> = active.iter().filter(|r| r.tls == "internal").map(|r| r.domain.to_ascii_lowercase()).collect();
    if !internal.is_empty() {
        policies.push(json!({ "subjects": internal, "issuers": [{ "module": "internal" }] }));
    }
    if let Some(email) = acme_email.filter(|e| !e.is_empty()) {
        policies.push(json!({ "issuers": [{ "module": "acme", "email": email }, { "module": "zerossl", "email": email }] }));
    }

    let mut apps = serde_json::Map::new();
    if !servers.is_empty() {
        apps.insert("http".into(), json!({ "servers": servers }));
    }
    if !policies.is_empty() {
        apps.insert("tls".into(), json!({ "automation": { "policies": policies } }));
    }
    json!({ "admin": { "listen": admin_listen }, "apps": apps })
}

async fn load_routes(state: &AppState) -> ApiResult<Vec<ProxyRoute>> {
    Ok(sqlx::query_as("SELECT id, domain, upstream, tls, enabled FROM proxy_routes ORDER BY domain COLLATE NOCASE")
        .fetch_all(&state.db)
        .await?)
}

async fn acme_email(state: &AppState) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = 'acme_email'")
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten()
}

fn admin_listen(url: &str) -> String {
    url.trim_start_matches("http://").trim_start_matches("https://").trim_end_matches('/').to_owned()
}

/// Push the routes to Caddy. `Ok(false)` when Caddy is not reachable.
pub async fn apply_proxy(state: &AppState) -> ApiResult<bool> {
    let routes = load_routes(state).await?;
    let config = caddy_config(&routes, acme_email(state).await.as_deref(), &admin_listen(&state.cfg.caddy_admin_url));
    let url = format!("{}/load", state.cfg.caddy_admin_url.trim_end_matches('/'));
    let response = match state.http.post(&url).header("Content-Type", "application/json").body(config.to_string()).send().await {
        Ok(r) => r,
        Err(err) if err.is_connect() || err.is_timeout() => return Ok(false),
        Err(err) => return Err(AppError::Internal(err.into())),
    };
    if response.status().is_success() {
        return Ok(true);
    }
    let body = response.text().await.unwrap_or_default();
    let message = serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or(body);
    Err(AppError::BadRequest(format!("Caddy rejected the configuration: {message}")))
}

/// Re-publish routes at startup (Caddy may have restarted with an empty config).
pub fn spawn_proxy_sync(state: AppState) {
    tokio::spawn(async move {
        for _ in 0..20 {
            match load_routes(&state).await {
                Ok(routes) if routes.is_empty() => return,
                Ok(_) => {}
                Err(_) => return,
            }
            match apply_proxy(&state).await {
                Ok(true) => {
                    tracing::info!("reverse proxy routes published to Caddy");
                    return;
                }
                Ok(false) => {}
                Err(err) => {
                    tracing::warn!(error = %err, "could not publish reverse proxy routes");
                    return;
                }
            }
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    });
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyOverview {
    caddy_reachable: bool,
    caddy_version: Option<String>,
    acme_email: Option<String>,
    routes: Vec<ProxyRoute>,
}

/// `GET /api/network/proxy`
pub async fn proxy(_user: AuthUser, State(state): State<AppState>) -> ApiResult<Json<ProxyOverview>> {
    let base = state.cfg.caddy_admin_url.trim_end_matches('/').to_owned();
    let reachable = state.http.get(format!("{base}/config/")).timeout(Duration::from_secs(3)).send().await.is_ok_and(|r| r.status().is_success());
    let version = if reachable {
        sys::run("caddy", ["version"], None, sys::SHORT).await.ok().filter(|o| o.success()).and_then(|o| o.stdout.split_whitespace().next().map(str::to_owned))
    } else {
        None
    };
    Ok(Json(ProxyOverview {
        caddy_reachable: reachable,
        caddy_version: version,
        acme_email: acme_email(&state).await,
        routes: load_routes(&state).await?,
    }))
}

fn validate_route(route: &mut ProxyRoute) -> ApiResult<()> {
    route.domain = route.domain.trim().trim_end_matches('.').to_ascii_lowercase();
    route.upstream = route.upstream.trim().trim_start_matches("http://").trim_end_matches('/').to_owned();
    // A bare port means an app published on this server.
    if !route.upstream.is_empty() && route.upstream.chars().all(|c| c.is_ascii_digit()) {
        route.upstream = format!("localhost:{}", route.upstream);
    }
    if !valid_domain(&route.domain) {
        return Err(AppError::BadRequest("enter a domain such as photos.example.com".into()));
    }
    if !valid_upstream(&route.upstream) {
        return Err(AppError::BadRequest("the target must be host:port, e.g. localhost:2283".into()));
    }
    if !matches!(route.tls.as_str(), "auto" | "internal" | "off") {
        return Err(AppError::BadRequest("unknown HTTPS mode".into()));
    }
    Ok(())
}

async fn publish_or_rollback(state: &AppState, rollback: impl std::future::Future<Output = Result<(), sqlx::Error>>) -> ApiResult<Json<Value>> {
    match apply_proxy(state).await {
        Ok(true) => Ok(Json(json!({ "applied": true }))),
        Ok(false) => Ok(Json(json!({ "applied": false, "warning": "Caddy is not running; the route is saved and will be published when it starts." }))),
        Err(err) => {
            rollback.await?;
            Err(err)
        }
    }
}

/// `POST /api/network/proxy`
pub async fn add_route(user: AuthUser, State(state): State<AppState>, Json(mut route): Json<ProxyRoute>) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    validate_route(&mut route)?;
    let id = sqlx::query("INSERT INTO proxy_routes (domain, upstream, tls, enabled, created_at) VALUES (?, ?, ?, ?, ?)")
        .bind(&route.domain)
        .bind(&route.upstream)
        .bind(&route.tls)
        .bind(route.enabled)
        .bind(db::now())
        .execute(&state.db)
        .await
        .map_err(|e| match e {
            sqlx::Error::Database(d) if d.is_unique_violation() => AppError::Conflict(format!("{} already has a route", route.domain)),
            other => other.into(),
        })?
        .last_insert_rowid();
    db::audit(&state.db, Some(&user.username), "proxy.add", Some(&format!("{} -> {}", route.domain, route.upstream)), None).await;
    let db = state.db.clone();
    publish_or_rollback(&state, async move { sqlx::query("DELETE FROM proxy_routes WHERE id = ?").bind(id).execute(&db).await.map(|_| ()) }).await
}

/// `PUT /api/network/proxy/{id}`
pub async fn update_route(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Json(mut route): Json<ProxyRoute>) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    validate_route(&mut route)?;
    let previous = load_routes(&state).await?.into_iter().find(|r| r.id == id).ok_or(AppError::NotFound)?;
    let save = |r: &ProxyRoute| {
        sqlx::query("UPDATE proxy_routes SET domain = ?, upstream = ?, tls = ?, enabled = ? WHERE id = ?")
            .bind(r.domain.clone())
            .bind(r.upstream.clone())
            .bind(r.tls.clone())
            .bind(r.enabled)
            .bind(id)
    };
    save(&route).execute(&state.db).await?;
    db::audit(&state.db, Some(&user.username), "proxy.update", Some(&route.domain), None).await;
    let db = state.db.clone();
    let restore = save(&previous);
    publish_or_rollback(&state, async move { restore.execute(&db).await.map(|_| ()) }).await
}

/// `DELETE /api/network/proxy/{id}`
pub async fn delete_route(user: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let result = sqlx::query("DELETE FROM proxy_routes WHERE id = ?").bind(id).execute(&state.db).await?;
    if result.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    db::audit(&state.db, Some(&user.username), "proxy.remove", Some(&id.to_string()), None).await;
    publish_or_rollback(&state, async { Ok(()) }).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxySettings {
    acme_email: String,
}

/// `PUT /api/network/proxy/settings` — e-mail address for Let's Encrypt.
pub async fn proxy_settings(user: AuthUser, State(state): State<AppState>, Json(body): Json<ProxySettings>) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let email = body.acme_email.trim();
    if !email.is_empty() && !(email.contains('@') && email.len() <= 254 && !email.contains(char::is_whitespace)) {
        return Err(AppError::BadRequest("enter a valid e-mail address".into()));
    }
    sqlx::query("INSERT INTO settings (key, value) VALUES ('acme_email', ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value")
        .bind(email)
        .execute(&state.db)
        .await?;
    publish_or_rollback(&state, async { Ok(()) }).await
}

// ---------------------------------------------------------------------------
// Tailscale and WireGuard
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TailscaleStatus {
    installed: bool,
    /// Running, NeedsLogin, Stopped, Starting or NoState.
    state: Option<String>,
    hostname: Option<String>,
    dns_name: Option<String>,
    ips: Vec<String>,
    auth_url: Option<String>,
}

async fn tailscale_status() -> TailscaleStatus {
    match sys::run("tailscale", ["status", "--json"], None, sys::SHORT).await {
        Ok(out) => {
            let v: Value = serde_json::from_str(&out.stdout).unwrap_or(Value::Null);
            TailscaleStatus {
                installed: true,
                state: v.get("BackendState").and_then(Value::as_str).map(str::to_owned),
                hostname: v.pointer("/Self/HostName").and_then(Value::as_str).map(str::to_owned),
                dns_name: v.pointer("/Self/DNSName").and_then(Value::as_str).map(|s| s.trim_end_matches('.').to_owned()),
                ips: v
                    .pointer("/Self/TailscaleIPs")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
                    .unwrap_or_default(),
                auth_url: v.get("AuthURL").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned),
            }
        }
        Err(_) => TailscaleStatus { installed: false, state: None, hostname: None, dns_name: None, ips: vec![], auth_url: None },
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tunnel {
    name: String,
    active: bool,
    enabled: bool,
}

async fn wireguard_tunnels() -> (bool, Vec<Tunnel>) {
    let installed = FsPath::new("/usr/bin/wg").exists() || FsPath::new("/usr/bin/wg-quick").exists();
    let active: Vec<String> = match sys::run("wg", ["show", "interfaces"], None, sys::SHORT).await {
        Ok(out) if out.success() => out.stdout.split_whitespace().map(str::to_owned).collect(),
        _ => Vec::new(),
    };
    let mut tunnels = Vec::new();
    if let Ok(mut dir) = tokio::fs::read_dir(WIREGUARD_DIR).await {
        while let Ok(Some(entry)) = dir.next_entry().await {
            let file = entry.file_name().to_string_lossy().into_owned();
            if let Some(name) = file.strip_suffix(".conf") {
                let enabled = service_active_or_enabled(&format!("wg-quick@{name}")).await;
                tunnels.push(Tunnel { active: active.iter().any(|a| a == name), enabled, name: name.to_owned() });
            }
        }
    }
    tunnels.sort_by(|a, b| a.name.cmp(&b.name));
    (installed, tunnels)
}

async fn service_active_or_enabled(unit: &str) -> bool {
    sys::run("systemctl", ["is-enabled", "--quiet", unit], None, sys::SHORT).await.is_ok_and(|o| o.success())
}

/// `GET /api/network/vpn`
pub async fn vpn(_user: AuthUser) -> Json<Value> {
    let (wg_installed, tunnels) = wireguard_tunnels().await;
    Json(json!({
        "tailscale": tailscale_status().await,
        "wireguard": { "installed": wg_installed, "tunnels": tunnels },
    }))
}

#[derive(Deserialize)]
pub struct TailscaleAction {
    action: String,
}

/// `POST /api/network/tailscale` — `up` (returns a login link when needed), `down` or `logout`.
pub async fn tailscale(user: AuthUser, State(state): State<AppState>, Json(body): Json<TailscaleAction>) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let result = match body.action.as_str() {
        "down" => {
            sys::run_ok("tailscale", ["down"], sys::SHORT).await?;
            json!({})
        }
        "logout" => {
            sys::run_ok("tailscale", ["logout"], sys::SHORT).await?;
            json!({})
        }
        "up" => json!({ "authUrl": tailscale_up().await? }),
        _ => return Err(AppError::BadRequest("unknown action".into())),
    };
    db::audit(&state.db, Some(&user.username), &format!("tailscale.{}", body.action), None, None).await;
    Ok(Json(result))
}

/// Start `tailscale up`. If the node needs to sign in, the command prints a
/// login URL and waits; it keeps running in the background until the user
/// approves (or ten minutes pass) and the URL is returned.
async fn tailscale_up() -> ApiResult<Option<String>> {
    let op = Op::Stream {
        program: "tailscale".into(),
        args: vec!["up".into(), "--accept-dns=false".into(), "--timeout=600s".into()],
    };
    let mut events = sys::agent()?.call(op).await?;
    let wait = async {
        while let Some(event) = events.recv().await {
            match event {
                feather_core::protocol::Event::Line { text, .. } => {
                    if let Some(url) = text.split_whitespace().find(|w| w.starts_with("https://")) {
                        return Ok(Some(url.to_owned()));
                    }
                }
                feather_core::protocol::Event::Error { error } => return Err(AppError::from(error)),
                _ => return Ok(None),
            }
        }
        Ok(None)
    };
    match tokio::time::timeout(Duration::from_secs(20), wait).await {
        Ok(result) => result,
        // Still connecting without asking for a login; report as started.
        Err(_) => Ok(None),
    }
}

/// `POST /api/network/wireguard/{name}/{up|down}` — also sets start at boot.
pub async fn wireguard_action(user: AuthUser, State(state): State<AppState>, Path((name, action)): Path<(String, String)>) -> ApiResult<StatusCode> {
    user.require_admin()?;
    if !valid_tunnel_name(&name) {
        return Err(AppError::NotFound);
    }
    let unit = format!("wg-quick@{name}");
    match action.as_str() {
        "up" => sys::run_ok("systemctl", ["enable", "--now", unit.as_str()], sys::LONG).await?,
        "down" => sys::run_ok("systemctl", ["disable", "--now", unit.as_str()], sys::LONG).await?,
        _ => return Err(AppError::NotFound),
    };
    db::audit(&state.db, Some(&user.username), &format!("wireguard.{action}"), Some(&name), None).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct NewTunnel {
    name: String,
    config: String,
}

/// `POST /api/network/wireguard` — save a tunnel configuration (as given by the VPN provider).
pub async fn add_wireguard(user: AuthUser, State(state): State<AppState>, Json(body): Json<NewTunnel>) -> ApiResult<StatusCode> {
    user.require_admin()?;
    if !valid_tunnel_name(&body.name) {
        return Err(AppError::BadRequest("tunnel names use up to 15 letters, digits, '-', '_' or '.'".into()));
    }
    feather_core::wireguard::validate(&body.config).map_err(AppError::BadRequest)?;
    sys::agent()?.action(Op::WireguardAdd { name: body.name.clone(), config: body.config }).await?;
    db::audit(&state.db, Some(&user.username), "wireguard.add", Some(&body.name), None).await;
    Ok(StatusCode::CREATED)
}

/// `DELETE /api/network/wireguard/{name}`
pub async fn remove_wireguard(user: AuthUser, State(state): State<AppState>, Path(name): Path<String>) -> ApiResult<StatusCode> {
    user.require_admin()?;
    if !valid_tunnel_name(&name) {
        return Err(AppError::NotFound);
    }
    sys::agent()?.action(Op::WireguardRemove { name: name.clone() }).await?;
    db::audit(&state.db, Some(&user.username), "wireguard.remove", Some(&name), None).await;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_configs() {
        let good = InterfaceConfig { mode: "static".into(), address: Some("192.168.1.20/24".into()), gateway: Some("192.168.1.1".into()), dns: vec!["1.1.1.1".into()] };
        assert!(validate_config(&good).is_ok());
        let text = render_networkd("enp3s0", &good);
        assert!(text.contains("Name=enp3s0") && text.contains("Address=192.168.1.20/24") && text.contains("Gateway=192.168.1.1") && text.contains("DNS=1.1.1.1"));
        assert_eq!(parse_networkd(&text), Some(good.clone()));

        let wrong_net = InterfaceConfig { gateway: Some("10.0.0.1".into()), ..good.clone() };
        assert!(validate_config(&wrong_net).is_err());
        let bad_cidr = InterfaceConfig { address: Some("192.168.1.20".into()), ..good.clone() };
        assert!(validate_config(&bad_cidr).is_err());
        let dhcp = InterfaceConfig { mode: "dhcp".into(), address: None, gateway: None, dns: vec![] };
        assert_eq!(parse_networkd(&render_networkd("eth0", &dhcp)).unwrap().mode, "dhcp");
    }

    #[test]
    fn domains_and_upstreams() {
        assert!(valid_domain("photos.example.com"));
        assert!(valid_domain("nas.home.arpa"));
        assert!(!valid_domain("localhost"));
        assert!(!valid_domain("-bad.example.com"));
        assert!(!valid_domain("a b.com"));
        assert!(valid_upstream("localhost:2283"));
        assert!(valid_upstream("192.168.1.5:80"));
        assert!(valid_upstream("[::1]:8096"));
        assert!(!valid_upstream("localhost"));
        assert!(!valid_upstream("host:99999"));
        assert!(!valid_upstream("a;b:80"));
    }

    #[test]
    fn caddy_configuration() {
        let routes = vec![
            ProxyRoute { id: 1, domain: "photos.example.com".into(), upstream: "localhost:2283".into(), tls: "auto".into(), enabled: true },
            ProxyRoute { id: 2, domain: "nas.home.arpa".into(), upstream: "localhost:8096".into(), tls: "internal".into(), enabled: true },
            ProxyRoute { id: 3, domain: "old.example.com".into(), upstream: "localhost:1".into(), tls: "auto".into(), enabled: false },
            ProxyRoute { id: 4, domain: "plain.lan.example".into(), upstream: "localhost:3000".into(), tls: "off".into(), enabled: true },
        ];
        let cfg = caddy_config(&routes, Some("me@example.com"), "127.0.0.1:2019");
        assert_eq!(cfg["admin"]["listen"], "127.0.0.1:2019");
        let tls_routes = cfg["apps"]["http"]["servers"]["feather_tls"]["routes"].as_array().unwrap();
        assert_eq!(tls_routes.len(), 2);
        assert_eq!(tls_routes[0]["handle"][0]["upstreams"][0]["dial"], "localhost:2283");
        let http_routes = cfg["apps"]["http"]["servers"]["feather_http"]["routes"].as_array().unwrap();
        assert_eq!(http_routes.len(), 1);
        let policies = cfg["apps"]["tls"]["automation"]["policies"].as_array().unwrap();
        assert_eq!(policies[0]["subjects"][0], "nas.home.arpa");
        assert_eq!(policies[1]["issuers"][0]["email"], "me@example.com");

        let empty = caddy_config(&[], None, "127.0.0.1:2019");
        assert!(empty["apps"].as_object().unwrap().is_empty());
    }
}
