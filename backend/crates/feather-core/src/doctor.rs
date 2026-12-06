//! Feather Doctor — deterministic diagnostic rules and previewed reversible fix plans (M6).
//!
//! All rules are pure functions over [`DiagnosticInput`], making them 100% deterministic
//! and verifiable via fault-injection tests without touching real hardware.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Critical,
    Warning,
    Info,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FixPlan {
    /// Typed action identifier executed by `POST /api/v1/doctor/fix`.
    pub action_id: String,
    pub title: String,
    pub description: String,
    pub reversible: bool,
    pub impact: String,
    pub steps: Vec<String>,
    /// Optional resource target (e.g. ZFS pool name or route).
    pub target: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub id: String,
    pub severity: Severity,
    pub category: String,
    pub title: String,
    pub summary: String,
    pub evidence: String,
    pub fix_plan: Option<FixPlan>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorReport {
    /// 0–100 diagnostic health summary (100 = no findings).
    pub health_score: u8,
    pub status: String,
    pub critical_count: usize,
    pub warning_count: usize,
    pub info_count: usize,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Default)]
pub struct VolumeCheck {
    pub mount_point: String,
    pub used_percent: f64,
    pub available_bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct DiskHealthCheck {
    pub device: String,
    pub model: String,
    pub smart_passed: Option<bool>,
    pub temp_c: Option<i64>,
    pub reallocated_sectors: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub struct PoolHealthCheck {
    pub name: String,
    pub state: String,
    pub read_errors: u64,
    pub write_errors: u64,
    pub checksum_errors: u64,
}

#[derive(Debug, Clone, Default)]
pub struct DiagnosticInput {
    pub cpu_percent: f64,
    pub memory_percent: f64,
    pub swap_percent: f64,
    pub cpu_temp_c: Option<f64>,
    pub load_1m: f64,
    pub logical_cores: usize,
    pub volumes: Vec<VolumeCheck>,
    pub disks: Vec<DiskHealthCheck>,
    pub zfs_pools: Vec<PoolHealthCheck>,
    pub firewall_enabled: bool,
    pub backup_jobs_count: usize,
    pub backup_readiness_score: u8,
    pub backup_stale: bool,
    pub failed_jobs_24h: usize,
    pub ups_on_battery: bool,
    pub ups_low_battery: bool,
    pub ups_charge_percent: Option<f64>,
    pub ab_slot_unverified: bool,
}

/// Evaluate all deterministic Feather Doctor rules against a real or fault-injected snapshot.
pub fn evaluate(input: &DiagnosticInput) -> DoctorReport {
    let mut findings = Vec::new();

    // 1. ZFS pool health
    for pool in &input.zfs_pools {
        let state_up = pool.state.to_uppercase();
        let io_errors = pool.read_errors + pool.write_errors + pool.checksum_errors;
        if matches!(state_up.as_str(), "DEGRADED" | "FAULTED" | "UNAVAIL" | "SUSPENDED") {
            findings.push(Finding {
                id: format!("zfs.pool_state.{}", pool.name),
                severity: Severity::Critical,
                category: "storage".into(),
                title: format!("ZFS pool `{}` is {}", pool.name, state_up),
                summary: "Redundancy is reduced or the pool cannot safely serve data. Inspect failing disks before writing more data.".into(),
                evidence: format!(
                    "Pool state={state_up}, read_err={}, write_err={}, cksum_err={}",
                    pool.read_errors, pool.write_errors, pool.checksum_errors
                ),
                fix_plan: Some(FixPlan {
                    action_id: "zfs_scrub".into(),
                    title: format!("Start ZFS scrub on `{}`", pool.name),
                    description: "Verify all blocks on healthy vdevs and repair silent checksum mismatches where parity exists.".into(),
                    reversible: true,
                    impact: "Moderate disk I/O while scrub runs; does not delete data.".into(),
                    steps: vec![
                        format!("Dispatch typed `zpool scrub {}` via feather-agent", pool.name),
                        "Monitor pool error counters in Storage until scrub finishes".into(),
                        "If a disk remains FAULTED, replace it physically and resilver".into(),
                    ],
                    target: Some(pool.name.clone()),
                }),
            });
        } else if io_errors > 0 {
            findings.push(Finding {
                id: format!("zfs.pool_errors.{}", pool.name),
                severity: Severity::Warning,
                category: "storage".into(),
                title: format!("ZFS pool `{}` reported {io_errors} I/O or checksum error(s)", pool.name),
                summary: "Run a scrub and check SATA/NVMe cabling and SMART counters.".into(),
                evidence: format!(
                    "read_err={}, write_err={}, cksum_err={}",
                    pool.read_errors, pool.write_errors, pool.checksum_errors
                ),
                fix_plan: Some(FixPlan {
                    action_id: "zfs_scrub".into(),
                    title: format!("Scrub ZFS pool `{}`", pool.name),
                    description: "Check data integrity across all pool blocks.".into(),
                    reversible: true,
                    impact: "Background disk read load until scrub completes.".into(),
                    steps: vec![format!("Run `zpool scrub {}` via feather-agent", pool.name)],
                    target: Some(pool.name.clone()),
                }),
            });
        }
    }

    // 2. Physical disk SMART & thermal health
    for disk in &input.disks {
        if disk.smart_passed == Some(false) {
            findings.push(Finding {
                id: format!("disk.smart_failed.{}", disk.device),
                severity: Severity::Critical,
                category: "storage".into(),
                title: format!("SMART health check FAILED on {}", disk.device),
                summary: "This drive is reporting imminent hardware failure. Back up data and replace it immediately.".into(),
                evidence: format!("device={}, model={}, smart_passed=false", disk.device, disk.model),
                fix_plan: None,
            });
        } else if let Some(realloc) = disk.reallocated_sectors
            && realloc > 0
        {
            findings.push(Finding {
                id: format!("disk.smart_reallocated.{}", disk.device),
                severity: Severity::Warning,
                category: "storage".into(),
                title: format!("Drive {} has {realloc} reallocated sector(s)", disk.device),
                summary: "Reallocated sectors indicate media wear; verify backups and watch for growth.".into(),
                evidence: format!("device={}, model={}, reallocated_sectors={realloc}", disk.device, disk.model),
                fix_plan: None,
            });
        }
        if let Some(t) = disk.temp_c
            && t >= 55
        {
            findings.push(Finding {
                id: format!("disk.temp_high.{}", disk.device),
                severity: if t >= 62 { Severity::Critical } else { Severity::Warning },
                category: "thermal".into(),
                title: format!("Drive {} temperature is high ({t}°C)", disk.device),
                summary: "Sustained drive temperatures above 55°C shorten HDD/SSD lifespan. Check enclosure airflow.".into(),
                evidence: format!("device={}, temperature={t}°C", disk.device),
                fix_plan: None,
            });
        }
    }

    // 3. Mounted volume capacity
    for vol in &input.volumes {
        if vol.used_percent >= 92.0 {
            findings.push(Finding {
                id: format!("storage.volume_full.{}", vol.mount_point),
                severity: Severity::Critical,
                category: "storage".into(),
                title: format!("Volume `{}` is {:.1}% full", vol.mount_point, vol.used_percent),
                summary: "Critically low free space can break container databases, ZFS copy-on-write, and OS updates.".into(),
                evidence: format!(
                    "mount={}, used={:.1}%, free_bytes={}",
                    vol.mount_point, vol.used_percent, vol.available_bytes
                ),
                fix_plan: Some(FixPlan {
                    action_id: "prune_metrics_history".into(),
                    title: "Prune old telemetry history & audit bloat".into(),
                    description: "Trim high-frequency metrics older than 24h and vacuum Feather's SQLite database.".into(),
                    reversible: false,
                    impact: "Keeps hourly rollups intact; reclaims local state space safely without touching user files.".into(),
                    steps: vec![
                        "Delete 1-minute metrics_samples older than 24 hours".into(),
                        "Run SQLite WAL checkpoint (PRAGMA wal_checkpoint(TRUNCATE))".into(),
                    ],
                    target: Some(vol.mount_point.clone()),
                }),
            });
        } else if vol.used_percent >= 82.0 {
            findings.push(Finding {
                id: format!("storage.volume_high.{}", vol.mount_point),
                severity: Severity::Warning,
                category: "storage".into(),
                title: format!("Volume `{}` is {:.1}% full", vol.mount_point, vol.used_percent),
                summary: "Consider freeing space or expanding storage before crossing 90%.".into(),
                evidence: format!(
                    "mount={}, used={:.1}%, free_bytes={}",
                    vol.mount_point, vol.used_percent, vol.available_bytes
                ),
                fix_plan: None,
            });
        }
    }

    // 4. CPU thermal & memory pressure
    if let Some(temp) = input.cpu_temp_c
        && temp >= 85.0
    {
        findings.push(Finding {
            id: "thermal.cpu_high".into(),
            severity: if temp >= 95.0 { Severity::Critical } else { Severity::Warning },
            category: "thermal".into(),
            title: format!("CPU temperature is high ({:.0}°C)", temp),
            summary: "Check cooling fans, dust filters, or switch to a quieter power/frequency governor.".into(),
            evidence: format!("cpu_package_temp={:.1}°C, cpu_usage={:.1}%", temp, input.cpu_percent),
            fix_plan: Some(FixPlan {
                action_id: "power_profile_quiet".into(),
                title: "Switch performance profile to Quiet".into(),
                description: "Lowers CPU EPP / governor aggression to reduce heat output while keeping services online.".into(),
                reversible: true,
                impact: "Reversible anytime from Settings → Power & hardware.".into(),
                steps: vec![
                    "Load current power profile configuration".into(),
                    "Apply `performance_profile = quiet` via feather-agent".into(),
                ],
                target: None,
            }),
        });
    }

    if input.memory_percent >= 92.0 {
        findings.push(Finding {
            id: "memory.pressure_high".into(),
            severity: if input.swap_percent >= 80.0 { Severity::Critical } else { Severity::Warning },
            category: "memory".into(),
            title: format!("Memory utilization is {:.0}%", input.memory_percent),
            summary: "High memory pressure risks out-of-memory container kills. Review heavy apps in Monitor or Containers.".into(),
            evidence: format!("mem_used={:.1}%, swap_used={:.1}%", input.memory_percent, input.swap_percent),
            fix_plan: None,
        });
    }

    if input.logical_cores > 0 && input.load_1m > (input.logical_cores as f64) * 2.5 {
        findings.push(Finding {
            id: "cpu.load_saturated".into(),
            severity: Severity::Warning,
            category: "system".into(),
            title: format!("System load ({:.2}) exceeds core count ({})", input.load_1m, input.logical_cores),
            summary: "Processes are queuing for CPU or disk I/O.".into(),
            evidence: format!("load_1m={:.2}, logical_cores={}", input.load_1m, input.logical_cores),
            fix_plan: None,
        });
    }

    // 5. UPS / Power continuity
    if input.ups_on_battery {
        let sev = if input.ups_low_battery || input.ups_charge_percent.is_some_and(|c| c <= 25.0) {
            Severity::Critical
        } else {
            Severity::Warning
        };
        findings.push(Finding {
            id: "power.ups_on_battery".into(),
            severity: sev,
            category: "power".into(),
            title: if input.ups_low_battery {
                "UPS battery is critically low — prepare for clean shutdown".into()
            } else {
                "Server is running on UPS battery power".into()
            },
            summary: "Utility AC power is out. Non-essential heavy jobs should pause until mains power returns.".into(),
            evidence: format!(
                "on_battery=true, low_battery={}, charge={}",
                input.ups_low_battery,
                input
                    .ups_charge_percent
                    .map(|c| format!("{c:.0}%"))
                    .unwrap_or_else(|| "unknown".into())
            ),
            fix_plan: None,
        });
    }

    // 6. Security: firewall disabled
    if !input.firewall_enabled {
        findings.push(Finding {
            id: "security.firewall_disabled".into(),
            severity: Severity::Warning,
            category: "security".into(),
            title: "Host nftables firewall is not active".into(),
            summary: "Enable Feather's default-deny firewall to restrict inbound traffic while preserving ports 8080/8443.".into(),
            evidence: "firewall_enabled=false".into(),
            fix_plan: Some(FixPlan {
                action_id: "firewall_enable_safe".into(),
                title: "Apply safe default-deny firewall (with 2-minute auto-revert)".into(),
                description: "Applies Feather's managed nftables ruleset keeping ports 8080/8443 reachable, with automatic rollback if unconfirmed.".into(),
                reversible: true,
                impact: "Always preserves Feather UI ports 8080/8443 and loopback; auto-reverts in 120s unless confirmed.".into(),
                steps: vec![
                    "Render default-deny nftables ruleset from existing allowed rules".into(),
                    "Syntax-check with `nft -c` and apply via feather-agent".into(),
                    "Confirm within 2 minutes in Settings → Firewall & exposure".into(),
                ],
                target: None,
            }),
        });
    }

    // 7. Backup posture
    if input.backup_jobs_count == 0 {
        findings.push(Finding {
            id: "backup.no_jobs".into(),
            severity: Severity::Warning,
            category: "backup".into(),
            title: "No Feather Time backup jobs configured".into(),
            summary: "Configure an encrypted restic backup job to protect /DATA/AppData and user files.".into(),
            evidence: format!("backup_jobs=0, readiness={}/100", input.backup_readiness_score),
            fix_plan: None,
        });
    } else if input.backup_stale {
        findings.push(Finding {
            id: "backup.stale".into(),
            severity: Severity::Warning,
            category: "backup".into(),
            title: "No successful backup completed in the last 7 days".into(),
            summary: "Check destination connectivity and run a backup job from the Backup screen.".into(),
            evidence: format!(
                "backup_jobs={}, stale=true, readiness={}/100",
                input.backup_jobs_count, input.backup_readiness_score
            ),
            fix_plan: None,
        });
    }

    // 8. Recent failed background jobs
    if input.failed_jobs_24h > 0 {
        findings.push(Finding {
            id: "system.failed_jobs".into(),
            severity: Severity::Info,
            category: "system".into(),
            title: format!("{} background job(s) failed in the last 24 hours", input.failed_jobs_24h),
            summary: "Review recent job output logs to confirm whether a retry is needed.".into(),
            evidence: format!("failed_jobs_24h={}", input.failed_jobs_24h),
            fix_plan: None,
        });
    }

    // 9. Unverified A/B boot slot
    if input.ab_slot_unverified {
        findings.push(Finding {
            id: "updates.slot_unverified".into(),
            severity: Severity::Warning,
            category: "updates".into(),
            title: "Active A/B OS slot has not been marked healthy".into(),
            summary: "Run Feather Rescue health verification so the bootloader does not roll back on next reboot.".into(),
            evidence: "ab_slot_unverified=true".into(),
            fix_plan: Some(FixPlan {
                action_id: "rescue_mark_good".into(),
                title: "Verify boot health & mark slot good".into(),
                description: "Runs Feather Rescue health checks and marks the active RAUC slot good if all checks pass.".into(),
                reversible: true,
                impact: "Commits the currently running OS image as the default boot slot.".into(),
                steps: vec![
                    "Run Op::RescueHealthCheck via feather-agent".into(),
                    "Mark active RAUC slot good if health checks succeed".into(),
                ],
                target: None,
            }),
        });
    }

    // Sort: Critical -> Warning -> Info
    findings.sort_by_key(|f| match f.severity {
        Severity::Critical => 0,
        Severity::Warning => 1,
        Severity::Info => 2,
    });

    let critical_count = findings.iter().filter(|f| f.severity == Severity::Critical).count();
    let warning_count = findings.iter().filter(|f| f.severity == Severity::Warning).count();
    let info_count = findings.iter().filter(|f| f.severity == Severity::Info).count();

    let penalty = (critical_count * 30 + warning_count * 12 + info_count * 3).min(100) as u8;
    let health_score = 100u8.saturating_sub(penalty);
    let status = if critical_count > 0 {
        "critical"
    } else if warning_count > 0 {
        "attention"
    } else {
        "healthy"
    }
    .to_owned();

    DoctorReport {
        health_score,
        status,
        critical_count,
        warning_count,
        info_count,
        findings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn healthy_input() -> DiagnosticInput {
        DiagnosticInput {
            cpu_percent: 18.0,
            memory_percent: 42.0,
            swap_percent: 0.0,
            cpu_temp_c: Some(41.0),
            load_1m: 0.45,
            logical_cores: 8,
            volumes: vec![VolumeCheck {
                mount_point: "/DATA".into(),
                used_percent: 48.0,
                available_bytes: 500_000_000_000,
            }],
            disks: vec![DiskHealthCheck {
                device: "/dev/sda".into(),
                model: "WD Red Plus".into(),
                smart_passed: Some(true),
                temp_c: Some(34),
                reallocated_sectors: Some(0),
            }],
            zfs_pools: vec![PoolHealthCheck {
                name: "tank".into(),
                state: "ONLINE".into(),
                read_errors: 0,
                write_errors: 0,
                checksum_errors: 0,
            }],
            firewall_enabled: true,
            backup_jobs_count: 1,
            backup_readiness_score: 85,
            backup_stale: false,
            failed_jobs_24h: 0,
            ups_on_battery: false,
            ups_low_battery: false,
            ups_charge_percent: Some(100.0),
            ab_slot_unverified: false,
        }
    }

    #[test]
    fn healthy_server_scores_100_with_zero_findings() {
        let report = evaluate(&healthy_input());
        assert_eq!(report.health_score, 100);
        assert_eq!(report.status, "healthy");
        assert!(report.findings.is_empty());
    }

    #[test]
    fn fault_injection_degraded_zfs_pool_and_failing_smart() {
        let mut inp = healthy_input();
        inp.zfs_pools[0].state = "DEGRADED".into();
        inp.zfs_pools[0].checksum_errors = 4;
        inp.disks[0].smart_passed = Some(false);

        let report = evaluate(&inp);
        assert_eq!(report.status, "critical");
        assert_eq!(report.critical_count, 2);
        let zfs_finding = report.findings.iter().find(|f| f.id == "zfs.pool_state.tank").unwrap();
        assert_eq!(zfs_finding.severity, Severity::Critical);
        assert_eq!(zfs_finding.fix_plan.as_ref().unwrap().action_id, "zfs_scrub");
        assert!(report.findings.iter().any(|f| f.id == "disk.smart_failed./dev/sda"));
    }

    #[test]
    fn fault_injection_full_disk_thermal_spike_ups_low_and_firewall_off() {
        let mut inp = healthy_input();
        inp.volumes[0].used_percent = 95.5;
        inp.cpu_temp_c = Some(96.0);
        inp.ups_on_battery = true;
        inp.ups_low_battery = true;
        inp.ups_charge_percent = Some(14.0);
        inp.firewall_enabled = false;
        inp.backup_stale = true;

        let report = evaluate(&inp);
        assert_eq!(report.status, "critical");
        assert_eq!(report.critical_count, 3); // volume full, CPU >=95C, UPS low battery
        assert_eq!(report.warning_count, 2); // firewall disabled, backup stale
        assert!(report.findings.iter().any(|f| f.id == "storage.volume_full./DATA" && f.fix_plan.is_some()));
        assert!(report.findings.iter().any(|f| f.id == "thermal.cpu_high" && f.fix_plan.as_ref().unwrap().action_id == "power_profile_quiet"));
        assert!(report.findings.iter().any(|f| f.id == "security.firewall_disabled" && f.fix_plan.as_ref().unwrap().action_id == "firewall_enable_safe"));
        assert!(report.findings.iter().any(|f| f.id == "power.ups_on_battery"));
        assert!(report.findings.iter().any(|f| f.id == "backup.stale"));
    }
}
