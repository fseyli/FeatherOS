//! Feather Doctor API — aggregates live host state into [`feather_core::doctor::DiagnosticInput`],
//! runs deterministic diagnostic rules, and executes admin-approved previewed fix plans (M6).

use std::net::SocketAddr;

use axum::{
    Json,
    extract::{ConnectInfo, State},
};
use feather_core::{
    doctor::{DiagnosticInput, DiskHealthCheck, DoctorReport, PoolHealthCheck, Severity, VolumeCheck, evaluate},
    power::{PerformanceProfile, PowerProfileConfig},
    protocol::Op,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::pulse::{emit_event, probe_power_quiet};
use crate::{
    auth::AuthUser,
    db, disks,
    error::{ApiResult, AppError},
    state::AppState,
    sys, zfs,
};

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct DoctorFixLogRow {
    pub id: i64,
    pub ts: i64,
    pub rule_id: String,
    pub action_id: String,
    pub status: String,
    pub detail: Option<String>,
    pub username: Option<String>,
}

async fn gather_diagnostic_input(state: &AppState) -> DiagnosticInput {
    let mut input = DiagnosticInput::default();

    // 1. Live telemetry snapshot
    let snap = state.telemetry.borrow().clone();
    input.cpu_percent = f64::from(snap.cpu.usage);
    input.memory_percent = if snap.memory.total > 0 {
        (snap.memory.used as f64 / snap.memory.total as f64) * 100.0
    } else {
        0.0
    };
    input.swap_percent = if snap.memory.swap_total > 0 {
        (snap.memory.swap_used as f64 / snap.memory.swap_total as f64) * 100.0
    } else {
        0.0
    };
    input.cpu_temp_c = snap.cpu.temperature.map(f64::from);
    input.load_1m = snap.load[0];
    input.logical_cores = snap.host.logical_cores;
    input.volumes = snap
        .disks
        .iter()
        .filter(|d| d.total > 0)
        .map(|d| VolumeCheck {
            mount_point: d.mount_point.clone(),
            used_percent: ((d.total.saturating_sub(d.available)) as f64 / d.total as f64) * 100.0,
            available_bytes: d.available,
        })
        .collect();

    // 2. Physical disks SMART health (best-effort on Linux using cached SMART)
    const COLUMNS: &str = "NAME,PATH,SIZE,TYPE,FSTYPE,MOUNTPOINT,UUID,MODEL,SERIAL,ROTA,TRAN,RM,LABEL";
    if let Ok(out) = sys::run("lsblk", ["-J", "-b", "-o", COLUMNS], None, sys::SHORT).await
        && out.success()
        && let Ok(all_disks) = disks::parse_lsblk(&out.stdout)
    {
        input.disks = all_disks
            .into_iter()
            .map(|d| {
                let smart = state.smart_cache.get(&d.path).flatten();
                DiskHealthCheck {
                    device: d.path,
                    model: d.model.unwrap_or_else(|| "Unknown".into()),
                    smart_passed: smart.as_ref().and_then(|s| s.passed),
                    temp_c: smart.as_ref().and_then(|s| s.temperature),
                    reallocated_sectors: smart.as_ref().and_then(|s| s.reallocated_sectors),
                }
            })
            .collect();
    }

    // 3. ZFS pool health (best-effort when zpool is installed)
    if let Ok(out) = sys::run("zpool", zfs::POOL_LIST_ARGS, None, sys::SHORT).await
        && out.success()
    {
        for pool in zfs::parse_pool_list(&out.stdout) {
            input.zfs_pools.push(PoolHealthCheck {
                name: pool.name,
                state: pool.health,
                read_errors: 0,
                write_errors: 0,
                checksum_errors: 0,
            });
        }
    }

    // 4. Firewall enabled setting
    input.firewall_enabled = super::security::load_firewall_config(&state.db)
        .await
        .map(|c| c.enabled)
        .unwrap_or(false);

    // 5. Backup posture
    let now = db::now();
    let job_stats: Vec<(i64, String, Option<i64>)> =
        sqlx::query_as("SELECT enabled, last_status, last_run_at FROM backup_jobs")
            .fetch_all(&state.db)
            .await
            .unwrap_or_default();
    let enabled_jobs: Vec<_> = job_stats.iter().filter(|(e, _, _)| *e != 0).collect();
    input.backup_jobs_count = enabled_jobs.len();
    let has_fresh = enabled_jobs
        .iter()
        .any(|(_, s, ts)| s == "success" && ts.is_some_and(|t| now - t < 7 * 86_400));
    input.backup_stale = !enabled_jobs.is_empty() && !has_fresh;
    input.backup_readiness_score = if has_fresh { 60 } else if !enabled_jobs.is_empty() { 20 } else { 0 };

    // 6. Recent failed jobs (24h)
    let failed_jobs: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM jobs WHERE status = 'failed' AND started_at >= ?",
    )
    .bind(now - 86_400)
    .fetch_one(&state.db)
    .await
    .unwrap_or((0,));
    input.failed_jobs_24h = failed_jobs.0.max(0) as usize;

    // 7. UPS status via power sensors probe
    if let Some(power) = probe_power_quiet().await
        && let Some(ups) = power.ups
    {
        input.ups_on_battery = ups.on_battery;
        input.ups_low_battery = ups.low_battery;
        input.ups_charge_percent = ups.charge_percent;
    }

    input
}

pub async fn report(State(state): State<AppState>, _user: AuthUser) -> ApiResult<Json<Value>> {
    let input = gather_diagnostic_input(&state).await;
    let rep: DoctorReport = evaluate(&input);
    let fixes: Vec<DoctorFixLogRow> = sqlx::query_as(
        "SELECT id, ts, rule_id, action_id, status, detail, username
         FROM doctor_fixes_log ORDER BY ts DESC LIMIT 20",
    )
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();

    Ok(Json(json!({
        "report": rep,
        "recentFixes": fixes,
        "checkedAt": db::now(),
    })))
}

pub async fn diagnose(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let input = gather_diagnostic_input(&state).await;
    let rep = evaluate(&input);
    for finding in &rep.findings {
        let sev = match finding.severity {
            Severity::Critical => "critical",
            Severity::Warning => "warning",
            Severity::Info => "info",
        };
        emit_event(&state, sev, &finding.category, &finding.title, Some(&finding.evidence), 1800).await;
    }
    db::audit(
        &state.db,
        Some(&user.username),
        "doctor.diagnose",
        Some(&format!("score={}, findings={}", rep.health_score, rep.findings.len())),
        Some(addr.ip()),
    )
    .await;
    Ok(Json(json!({ "report": rep, "checkedAt": db::now() })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyFixBody {
    rule_id: String,
    action_id: String,
    target: Option<String>,
}

pub async fn apply_fix(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(body): Json<ApplyFixBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;

    let outcome: Result<String, String> = match body.action_id.as_str() {
        "prune_metrics_history" => {
            let cutoff = db::now() - 86_400;
            let deleted = sqlx::query("DELETE FROM metrics_samples WHERE ts < ?")
                .bind(cutoff)
                .execute(&state.db)
                .await
                .map(|r| r.rows_affected())
                .unwrap_or(0);
            let _ = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)").execute(&state.db).await;
            Ok(format!("Pruned {deleted} old 1-minute metric rows and checkpointed SQLite WAL."))
        }
        "zfs_scrub" => {
            let pool = body.target.as_deref().unwrap_or("").trim();
            if !zfs::valid_pool_name(pool) {
                return Err(AppError::BadRequest("invalid ZFS pool name".into()));
            }
            let _guard = state.lock_stack("__disk_maintenance")?;
            super::insights::allow_scrub(&state,pool).await?;
            match sys::run("zpool", ["scrub", pool], None, sys::SHORT).await {
                Ok(out) if out.success() => Ok(format!("Started ZFS scrub on `{pool}`.")),
                Ok(out) => Err(format!("zpool scrub failed: {}", out.error_text())),
                Err(err) => Err(err.to_string()),
            }
        }
        "firewall_enable_safe" => {
            let mut cfg = super::security::load_firewall_config(&state.db).await?;
            cfg.enabled = true;
            super::security::save_firewall_config(&state.db, &cfg).await?;
            match sys::agent()?.action(Op::FirewallApply { config: cfg }).await {
                Ok(_) => Ok("Applied safe default-deny nftables firewall keeping ports 8080/8443 open.".into()),
                Err(err) => Err(err.to_string()),
            }
        }
        "power_profile_quiet" => {
            let cfg = PowerProfileConfig {
                performance_profile: PerformanceProfile::Quiet,
                ..PowerProfileConfig::default()
            };
            match sys::agent()?.action(Op::PowerProfileApply { config: cfg }).await {
                Ok(_) => Ok("Applied Quiet performance profile via feather-agent.".into()),
                Err(err) => Err(err.to_string()),
            }
        }
        "rescue_mark_good" => match sys::agent()?.action(Op::RescueHealthCheck { mark_good: true }).await {
            Ok(_) => Ok("Feather Rescue health check passed and active slot marked good.".into()),
            Err(err) => Err(err.to_string()),
        },
        _ => return Err(AppError::BadRequest(format!("unknown Doctor fix action `{}`", body.action_id))),
    };

    let (status, detail) = match &outcome {
        Ok(msg) => ("applied", msg.clone()),
        Err(msg) => ("failed", msg.clone()),
    };

    let _ = sqlx::query(
        "INSERT INTO doctor_fixes_log (ts, rule_id, action_id, status, detail, username) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(db::now())
    .bind(&body.rule_id)
    .bind(&body.action_id)
    .bind(status)
    .bind(&detail)
    .bind(&user.username)
    .execute(&state.db)
    .await;

    db::audit(
        &state.db,
        Some(&user.username),
        "doctor.fix",
        Some(&format!("{} ({status})", body.action_id)),
        Some(addr.ip()),
    )
    .await;

    Ok(Json(json!({
        "ok": outcome.is_ok(),
        "status": status,
        "detail": detail,
    })))
}
