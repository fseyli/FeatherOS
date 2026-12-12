//! Unified background scheduler (Wave 1).
//!
//! Runs every 60 seconds and autonomously executes:
//! - Scheduled & threshold-based Feather Flow rules (`flow_rules`)
//! - Enabled HA blueprint/health replications (`ha_replications`)
//! - Scheduled backup job due-checks (`backup_jobs`)
//!
//! Respects the user's configured `maintenance_windows` and `energy_mode`.

use std::time::Duration;

use serde_json::Value;

use crate::{
    api::{phase5::in_maintenance_window, pulse::emit_event},
    db,
    state::AppState,
};

pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(20)).await;
        loop {
            run_cycle(&state).await;
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    });
}

/// Convert a schedule cadence name to its interval in seconds.
pub fn schedule_interval_secs(schedule: &str) -> Option<i64> {
    match schedule {
        "hourly" => Some(3600),
        "daily" => Some(86_400),
        "weekly" => Some(7 * 86_400),
        "monthly" => Some(30 * 86_400),
        _ => None,
    }
}

/// Returns true if a job with `schedule` and `last_run_at` is due at `now`.
pub fn is_due(schedule: &str, last_run_at: Option<i64>, now: i64) -> bool {
    let Some(interval) = schedule_interval_secs(schedule) else {
        return false;
    };
    match last_run_at {
        None => true,
        Some(prev) => now - prev >= interval,
    }
}

async fn heavy_maintenance_allowed(state: &AppState, now: i64) -> bool {
    let row: Option<(i64, i64, String, i64)> = sqlx::query_as(
        "SELECT start_hour, end_hour, energy_mode, enabled FROM maintenance_windows WHERE id = 1",
    )
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();
    let Some((start_h, end_h, mode, enabled)) = row else {
        return true;
    };
    if enabled == 0 || matches!(mode.as_str(), "balanced") {
        return true;
    }
    let hour = ((now / 3600) % 24) as u8;
    in_maintenance_window(hour, start_h, end_h)
}

async fn run_cycle(state: &AppState) {
    let now = db::now();
    evaluate_flows(state, now).await;

    if heavy_maintenance_allowed(state, now).await {
        if let Err(err) = schedule_backups(state, now).await {
            tracing::warn!(%err, "backup scheduler failed");
        }
        if let Err(err) = schedule_drills(state, now).await {
            tracing::warn!(%err, "restore drill scheduler failed");
        }
        // Network stalls must never hold up local backup or maintenance ticks.
        if let Ok(guard) = state.lock_stack("__scheduled_peers") {
            let worker = state.clone();
            tokio::spawn(async move {
                let _guard = guard;
                evaluate_ha_replications(&worker, now).await;
            });
        }
    }
}

async fn schedule_drills(state: &AppState, now: i64) -> Result<(), sqlx::Error> {
    let window: Option<(i64,i64,bool)> = sqlx::query_as(
        "SELECT start_hour,end_hour,enabled FROM maintenance_windows WHERE id=1")
        .fetch_optional(&state.db).await?;
    let (start,end,enabled) = window.unwrap_or((2,5,true));
    if !enabled || in_maintenance_window(((now/3600)%24) as u8,start,end) {
        crate::api::backups::schedule_drills(state,now).await?;
    }
    Ok(())
}

async fn schedule_backups(state: &AppState, now: i64) -> Result<(), sqlx::Error> {
    let rows: Vec<(i64, String, Option<i64>)> = sqlx::query_as(
        "SELECT id, schedule, NULLIF(MAX(COALESCE(last_started_at,0), COALESCE(last_run_at,0)),0)
         FROM backup_jobs WHERE enabled=1 AND schedule!='manual'"
    ).fetch_all(&state.db).await?;
    for (id, cadence, last) in rows {
        if is_due(&cadence, last, now)
            && let Err(err) = crate::api::backups::start_backup(state, id, "scheduler", true).await {
            tracing::debug!(id, %err, "scheduled backup skipped");
        }
    }
    Ok(())
}

async fn evaluate_flows(state: &AppState, now: i64) {
    type FlowRow = (i64, String, String, String, String, String, Option<i64>);
    let rows: Vec<FlowRow> = sqlx::query_as(
        "SELECT id, name, trigger_kind, trigger_config, action_kind, action_config, last_run_at
         FROM flow_rules WHERE enabled != 0",
    )
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();

    let snap = state.telemetry.borrow().clone();
    let mem_pct = if snap.memory.total > 0 {
        (snap.memory.used as f64 / snap.memory.total as f64) * 100.0
    } else {
        0.0
    };

    for (id, name, trigger_kind, trigger_cfg, action_kind, action_cfg, last_run_at) in rows {
        let should_fire = match trigger_kind.as_str() {
            "schedule" => {
                let cfg: Value = serde_json::from_str(&trigger_cfg).unwrap_or(Value::Null);
                let cadence = cfg.get("schedule").and_then(Value::as_str).unwrap_or("daily");
                is_due(cadence, last_run_at, now)
            }
            "threshold" => {
                // Cooldown 30 minutes between threshold triggers.
                if last_run_at.is_some_and(|t| now - t < 1800) {
                    false
                } else {
                    let cfg: Value = serde_json::from_str(&trigger_cfg).unwrap_or(Value::Null);
                    let metric = cfg.get("metric").and_then(Value::as_str).unwrap_or("cpu");
                    let above = cfg.get("above").and_then(Value::as_f64).unwrap_or(90.0);
                    match metric {
                        "cpu" => f64::from(snap.cpu.usage) >= above,
                        "memory" => mem_pct >= above,
                        "temp" => snap.cpu.temperature.is_some_and(|t| f64::from(t) >= above),
                        _ => false,
                    }
                }
            }
            _ => false,
        };

        if !should_fire {
            continue;
        }

        let claim = sqlx::query("UPDATE flow_rules SET last_run_at=?, last_status='failed',
            last_output='Interrupted before completion' WHERE id=? AND enabled=1 AND last_run_at IS ?")
            .bind(now).bind(id).bind(last_run_at).execute(&state.db).await;
        if !claim.is_ok_and(|r| r.rows_affected()==1) { continue; }
        let (status, output) = match action_kind.as_str() {
            "event_log" | "doctor_diagnose" => {
                emit_event(
                    state,
                    "info",
                    "flow",
                    &format!("Scheduled flow ran: {name}"),
                    Some(&action_cfg),
                    300,
                )
                .await;
                ("success", format!("Executed `{action_kind}` via scheduler"))
            }
            "prune_metrics" => {
                let deleted = sqlx::query("DELETE FROM metrics_samples WHERE ts < ?")
                    .bind(now - 86_400)
                    .execute(&state.db)
                    .await
                    .map(|r| r.rows_affected())
                    .unwrap_or(0);
                ("success", format!("Scheduled prune removed {deleted} rows"))
            }
            _ => ("failed", format!("Scheduled action {action_kind} is unavailable")),
        };

        let _ = sqlx::query("UPDATE flow_rules SET last_run_at = ?, last_status = ?, last_output = ? WHERE id = ?")
            .bind(now)
            .bind(status)
            .bind(&output)
            .bind(id)
            .execute(&state.db)
            .await;
    }
}

async fn evaluate_ha_replications(state: &AppState, now: i64) {
    let rows: Vec<(i64,String,Option<i64>)> = sqlx::query_as(
        "SELECT id,schedule,last_checked_at FROM ha_replications WHERE enabled=1"
    ).fetch_all(&state.db).await.unwrap_or_default();
    for (id, cadence, last) in rows {
        if is_due(&cadence, last, now) && let Err(err) = crate::api::phase5::check_peer(state, id).await {
            tracing::warn!(id, %err, "replication peer check failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_due_checks_work() {
        assert!(is_due("hourly", None, 10_000));
        assert!(!is_due("hourly", Some(9_000), 10_000));
        assert!(is_due("hourly", Some(6_000), 10_000));
        assert!(!is_due("manual", None, 10_000));
    }
}
