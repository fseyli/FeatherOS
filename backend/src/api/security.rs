//! First-boot OOBE checklist, nftables firewall (with 2-minute confirm-or-revert),
//! listening-socket exposure monitor, audit log viewer, and power profile settings.

use std::{net::SocketAddr, time::Duration};

use axum::{
    Json,
    extract::{ConnectInfo, Path, Query, State},
};
use feather_core::{
    firewall::{FirewallConfig, FirewallRule, ListeningSocket},
    power::{PowerCapabilities, PowerProfileConfig},
    protocol::Op,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::task::AbortHandle;

use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    state::AppState,
    sys,
};

const REVERT_WINDOW: Duration = Duration::from_secs(120);

pub struct PendingFirewall {
    pub revert_at: i64,
    pub abort: AbortHandle,
}

// ---------------------------------------------------------------------------
// First-boot OOBE checklist (Install13FirstBoot)
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OobeStep {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub done: bool,
    pub action_label: String,
    pub route: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OobeStatus {
    pub dismissed: bool,
    pub completed_count: usize,
    pub total_count: usize,
    pub steps: Vec<OobeStep>,
}

pub async fn oobe_status(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<OobeStatus>> {
    let dismissed = setting_get(&state.db, "oobe_dismissed").await?.as_deref() == Some("true");
    let power_reviewed = setting_get(&state.db, "oobe_step_power").await?.as_deref() == Some("done");
    let backup_reviewed = setting_get(&state.db, "oobe_step_backup").await?.as_deref() == Some("done");

    let (totp_enabled,): (i64,) = sqlx::query_as("SELECT totp_enabled FROM users WHERE id = ?")
        .bind(user.id)
        .fetch_one(&state.db)
        .await?;
    let (passkey_count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM passkeys WHERE user_id = ?")
        .bind(user.id)
        .fetch_one(&state.db)
        .await
        .unwrap_or((0,));
    let mfa_done = totp_enabled != 0 || passkey_count > 0 || super::approvals::login_needs_phone(&state, user.id).await.unwrap_or(false);

    let fw_cfg = load_firewall_config(&state.db).await?;
    let (shares_count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM shares")
        .fetch_one(&state.db)
        .await
        .unwrap_or((0,));
    let (routes_count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM proxy_routes")
        .fetch_one(&state.db)
        .await
        .unwrap_or((0,));

    let steps = vec![
        OobeStep {
            id: "health".into(),
            title: "System is healthy".into(),
            detail: format!("Feather OS {} · web service and job engine running", env!("CARGO_PKG_VERSION")),
            done: true,
            action_label: "Monitor".into(),
            route: "monitor".into(),
        },
        OobeStep {
            id: "mfa".into(),
            title: "Add a passkey or two-step sign in".into(),
            detail: if mfa_done {
                "Account protected with two-step sign in / passkey".into()
            } else {
                "Protect your administrator account with TOTP or a passkey".into()
            },
            done: mfa_done,
            action_label: "Set up".into(),
            route: "settings".into(),
        },
        OobeStep {
            id: "firewall".into(),
            title: "Enable the default-deny firewall".into(),
            detail: if fw_cfg.enabled {
                "Default-deny nftables firewall is active".into()
            } else {
                "Block unexpected inbound ports while keeping 8080/8443 reachable".into()
            },
            done: fw_cfg.enabled,
            action_label: "Configure".into(),
            route: "settings".into(),
        },
        OobeStep {
            id: "storage".into(),
            title: "Set up storage and network shares".into(),
            detail: if shares_count > 0 {
                format!("{shares_count} network share(s) configured")
            } else {
                "Check disks, create or import a ZFS pool, or add SMB/NFS shares".into()
            },
            done: shares_count > 0,
            action_label: "Open Storage".into(),
            route: "storage".into(),
        },
        OobeStep {
            id: "network".into(),
            title: "Configure domains or remote access".into(),
            detail: if routes_count > 0 {
                format!("{routes_count} HTTPS domain route(s) configured")
            } else {
                "Connect Tailscale/WireGuard or map domains with Caddy".into()
            },
            done: routes_count > 0,
            action_label: "Connect".into(),
            route: "network".into(),
        },
        OobeStep {
            id: "power".into(),
            title: "Review power & device settings".into(),
            detail: "Lid-closed mode, never sleep, watchdog and Wake-on-LAN".into(),
            done: power_reviewed,
            action_label: "Review".into(),
            route: "settings".into(),
        },
        OobeStep {
            id: "backup".into(),
            title: "Plan your backups".into(),
            detail: "Export your recovery settings and verify critical data folders".into(),
            done: backup_reviewed,
            action_label: "Mark done".into(),
            route: "settings".into(),
        },
    ];

    let completed_count = steps.iter().filter(|s| s.done).count();
    let total_count = steps.len();
    Ok(Json(OobeStatus {
        dismissed,
        completed_count,
        total_count,
        steps,
    }))
}

pub async fn oobe_dismiss(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    setting_set(&state.db, "oobe_dismissed", "true").await?;
    db::audit(&state.db, Some(&user.username), "oobe.dismissed", None, Some(addr.ip())).await;
    Ok(Json(json!({ "dismissed": true })))
}

pub async fn oobe_complete_step(
    State(state): State<AppState>,
    user: AuthUser,
    Path(step): Path<String>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    if !matches!(step.as_str(), "power" | "backup") {
        return Err(AppError::BadRequest("step is tracked automatically".into()));
    }
    setting_set(&state.db, &format!("oobe_step_{step}"), "done").await?;
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------------------
// Firewall (nftables via agent, with 2-minute confirm-or-revert)
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FirewallResponse {
    pub config: FirewallConfig,
    pub preview_nft: String,
    pub pending_revert_at: Option<i64>,
    pub apply_warning: Option<String>,
}

pub async fn get_firewall(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<FirewallResponse>> {
    user.require_admin()?;
    let config = load_firewall_config(&state.db).await?;
    let preview_nft = feather_core::firewall::render_nftables(&config)?;
    let pending_revert_at = state
        .firewall_pending
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|p| p.revert_at);
    Ok(Json(FirewallResponse {
        config,
        preview_nft,
        pending_revert_at,
        apply_warning: None,
    }))
}

pub async fn update_firewall(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    headers: axum::http::HeaderMap,
    Json(config): Json<FirewallConfig>,
) -> ApiResult<Json<FirewallResponse>> {
    user.require_admin()?;
    super::approvals::guard(&state, &user, &headers, "Change the firewall").await?;
    let preview_nft = feather_core::firewall::render_nftables(&config)?;

    // Persist desired config in SQLite first.
    save_firewall_config(&state.db, &config).await?;

    // Apply via agent; on non-Linux dev hosts report cleanly without fabricating nft success.
    let mut apply_warning = None;
    let mut pending_revert_at = None;
    match sys::agent()?.action(Op::FirewallApply { config: config.clone() }).await {
        Ok(_) => {
            let revert_at = db::now() + REVERT_WINDOW.as_secs() as i64;
            let state_clone = state.clone();
            let handle = tokio::spawn(async move {
                tokio::time::sleep(REVERT_WINDOW).await;
                tracing::warn!("firewall change was not confirmed within 2 minutes; rolling back");
                if let Ok(agent) = sys::agent() {
                    let _ = agent.action(Op::FirewallRestore).await;
                }
                let mut guard = state_clone.firewall_pending.lock().unwrap_or_else(|e| e.into_inner());
                *guard = None;
            });
            let mut guard = state.firewall_pending.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(old) = guard.replace(PendingFirewall { revert_at, abort: handle.abort_handle() }) {
                old.abort.abort();
            }
            pending_revert_at = Some(revert_at);
        }
        Err(err) if err.kind == feather_core::ErrorKind::Unavailable => {
            apply_warning = Some(format!("Saved rules, but did not apply to kernel: {}", err.message));
        }
        Err(err) => return Err(err.into()),
    }

    db::audit(
        &state.db,
        Some(&user.username),
        "security.firewall_updated",
        Some(&format!("enabled={} rules={}", config.enabled, config.rules.len())),
        Some(addr.ip()),
    )
    .await;

    Ok(Json(FirewallResponse {
        config,
        preview_nft,
        pending_revert_at,
        apply_warning,
    }))
}

pub async fn confirm_firewall(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let had_pending = {
        let mut guard = state.firewall_pending.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = guard.take() {
            p.abort.abort();
            true
        } else {
            false
        }
    };
    if had_pending {
        let _ = sys::agent()?.action(Op::FirewallCommit).await;
        db::audit(&state.db, Some(&user.username), "security.firewall_confirmed", None, Some(addr.ip())).await;
    }
    Ok(Json(json!({ "confirmed": had_pending })))
}

// ---------------------------------------------------------------------------
// Exposure monitor (listening sockets vs firewall)
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExposureEntry {
    pub proto: String,
    pub bind_addr: String,
    pub port: u16,
    pub process: Option<String>,
    /// `"local"`, `"protected"`, `"allowed_lan"`, or `"exposed"`.
    pub status: String,
    pub note: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExposureResponse {
    pub available: bool,
    pub firewall_enabled: bool,
    pub note: Option<String>,
    pub entries: Vec<ExposureEntry>,
}

pub async fn exposure_monitor(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<ExposureResponse>> {
    user.require_admin()?;
    let fw = load_firewall_config(&state.db).await?;
    match sys::agent()?.action(Op::ListSockets).await {
        Ok(val) => {
            let sockets: Vec<ListeningSocket> = serde_json::from_value(val).unwrap_or_default();
            let entries = sockets.into_iter().map(|s| classify_socket(s, &fw)).collect();
            Ok(Json(ExposureResponse {
                available: true,
                firewall_enabled: fw.enabled,
                note: None,
                entries,
            }))
        }
        Err(err) => Ok(Json(ExposureResponse {
            available: false,
            firewall_enabled: fw.enabled,
            note: Some(err.message),
            entries: Vec::new(),
        })),
    }
}

fn classify_socket(s: ListeningSocket, fw: &FirewallConfig) -> ExposureEntry {
    if !s.binds_all {
        return ExposureEntry {
            proto: s.proto,
            bind_addr: s.bind_addr,
            port: s.port,
            process: s.process,
            status: "local".into(),
            note: "Bound to loopback/specific address only".into(),
        };
    }
    if !fw.enabled {
        return ExposureEntry {
            proto: s.proto,
            bind_addr: s.bind_addr,
            port: s.port,
            process: s.process,
            status: "exposed".into(),
            note: "Firewall disabled — listening on all interfaces".into(),
        };
    }
    if s.proto == "tcp" && matches!(s.port, 8080 | 8443) {
        return ExposureEntry {
            proto: s.proto,
            bind_addr: s.bind_addr,
            port: s.port,
            process: s.process,
            status: "allowed_lan".into(),
            note: "Feather OS management UI".into(),
        };
    }
    if s.proto == "tcp" && s.port == 22 && fw.allow_ssh {
        return ExposureEntry {
            proto: s.proto,
            bind_addr: s.bind_addr,
            port: s.port,
            process: s.process,
            status: "exposed".into(),
            note: "SSH allowed by firewall".into(),
        };
    }
    if s.proto == "tcp" && matches!(s.port, 445 | 2049 | 111) && fw.allow_shares_lan {
        return ExposureEntry {
            proto: s.proto,
            bind_addr: s.bind_addr,
            port: s.port,
            process: s.process,
            status: "allowed_lan".into(),
            note: "File share port (LAN only)".into(),
        };
    }
    if let Some(rule) = fw.rules.iter().find(|r| r.enabled && r.proto == s.proto && r.port == s.port) {
        let (st, note) = if rule.action == "drop" {
            ("protected", "Blocked by custom firewall rule")
        } else if rule.source == "lan" {
            ("allowed_lan", "Allowed on LAN by custom rule")
        } else {
            ("exposed", "Allowed from any network by custom rule")
        };
        return ExposureEntry {
            proto: s.proto,
            bind_addr: s.bind_addr,
            port: s.port,
            process: s.process,
            status: st.into(),
            note: note.into(),
        };
    }
    let (status, note) = if fw.default_inbound == "drop" {
        ("protected", "Blocked inbound by default-deny firewall")
    } else {
        ("exposed", "Open (default inbound policy is accept)")
    };
    ExposureEntry {
        proto: s.proto,
        bind_addr: s.bind_addr,
        port: s.port,
        process: s.process,
        status: status.into(),
        note: note.into(),
    }
}

// ---------------------------------------------------------------------------
// Audit log viewer (admin only)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct AuditQuery {
    limit: Option<i64>,
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AuditItem {
    pub id: i64,
    pub ts: i64,
    pub username: Option<String>,
    pub action: String,
    pub detail: Option<String>,
    pub ip: Option<String>,
}

pub async fn audit_log(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<AuditQuery>,
) -> ApiResult<Json<Vec<AuditItem>>> {
    user.require_admin()?;
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let rows: Vec<AuditItem> = sqlx::query_as(
        "SELECT id, ts, username, action, detail, ip FROM audit_log ORDER BY ts DESC, id DESC LIMIT ?",
    )
    .bind(limit)
    .fetch_all(&state.db)
    .await?;

    Ok(Json(rows))
}

// ---------------------------------------------------------------------------
// Power & device profile (Settings › Power & hardware)
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PowerSettingsResponse {
    pub capabilities: PowerCapabilities,
    pub config: PowerProfileConfig,
}

pub async fn get_power_profile(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<PowerSettingsResponse>> {
    user.require_admin()?;
    let val = sys::agent()?.action(Op::PowerProbe).await?;
    let capabilities: PowerCapabilities =
        serde_json::from_value(val).map_err(|e| AppError::Internal(e.into()))?;
    let config = match setting_get(&state.db, "power_profile").await? {
        Some(raw) => serde_json::from_str(&raw).unwrap_or_else(|_| PowerProfileConfig::recommended_for(&capabilities)),
        None => PowerProfileConfig::recommended_for(&capabilities),
    };
    Ok(Json(PowerSettingsResponse { capabilities, config }))
}

pub async fn save_power_profile(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(config): Json<PowerProfileConfig>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    config.validate()?;
    let raw = serde_json::to_string(&config).map_err(|e| AppError::Internal(e.into()))?;
    setting_set(&state.db, "power_profile", &raw).await?;
    setting_set(&state.db, "oobe_step_power", "done").await?;

    let mut warning = None;
    let mut report = Value::Null;
    match sys::agent()?.action(Op::PowerProfileApply { config }).await {
        Ok(v) => report = v,
        Err(err) if err.kind == feather_core::ErrorKind::Unavailable => {
            warning = Some(format!("Saved profile, but live apply requires Linux: {}", err.message));
        }
        Err(err) => return Err(err.into()),
    }
    db::audit(&state.db, Some(&user.username), "system.power_profile_saved", None, Some(addr.ip())).await;
    Ok(Json(json!({ "ok": true, "warning": warning, "report": report })))
}

// ---------------------------------------------------------------------------
// Settings / DB helpers
// ---------------------------------------------------------------------------

pub(crate) async fn setting_get(pool: &sqlx::SqlitePool, key: &str) -> ApiResult<Option<String>> {
    let row: Option<(String,)> = sqlx::query_as("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(pool)
        .await?;
    Ok(row.map(|(v,)| v))
}

pub(crate) async fn setting_set(pool: &sqlx::SqlitePool, key: &str, value: &str) -> ApiResult<()> {
    sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)")
        .bind(key)
        .bind(value)
        .execute(pool)
        .await?;
    Ok(())
}

pub(crate) async fn load_firewall_config(pool: &sqlx::SqlitePool) -> ApiResult<FirewallConfig> {
    let mut cfg: FirewallConfig = match setting_get(pool, "firewall_base").await? {
        Some(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        None => FirewallConfig::default(),
    };
    let rows: Vec<(i64, i64, String, String, String, String, i64)> = sqlx::query_as(
        "SELECT id, port, proto, source, action, comment, enabled FROM firewall_rules ORDER BY id ASC",
    )
    .fetch_all(pool)
    .await?;
    cfg.rules = rows
        .into_iter()
        .map(|(id, port, proto, source, action, comment, enabled)| FirewallRule {
            id,
            port: port as u16,
            proto,
            source,
            action,
            comment,
            enabled: enabled != 0,
        })
        .collect();
    Ok(cfg)
}

pub(crate) async fn save_firewall_config(pool: &sqlx::SqlitePool, cfg: &FirewallConfig) -> ApiResult<()> {
    let mut base = cfg.clone();
    base.rules.clear();
    let raw = serde_json::to_string(&base).map_err(|e| AppError::Internal(e.into()))?;
    setting_set(pool, "firewall_base", &raw).await?;

    sqlx::query("DELETE FROM firewall_rules").execute(pool).await?;
    for r in &cfg.rules {
        sqlx::query(
            "INSERT INTO firewall_rules (port, proto, source, action, comment, enabled) VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(r.port as i64)
        .bind(&r.proto)
        .bind(&r.source)
        .bind(&r.action)
        .bind(&r.comment)
        .bind(i64::from(r.enabled))
        .execute(pool)
        .await?;
    }
    Ok(())
}
