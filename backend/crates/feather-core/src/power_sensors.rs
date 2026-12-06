//! Real power & UPS sensor probing (M6).
//!
//! Reads actual hardware counters when available:
//! - Intel/AMD RAPL CPU package energy (`/sys/class/powercap/intel-rapl:*/energy_uj`)
//! - Linux battery discharge power (`/sys/class/power_supply/BAT*/power_now`)
//! - External UPS via NUT (`upsc -l` + `upsc <name>@localhost`)
//!
//! Never invents wattage: when no sensor is exposed by the OS or hardware,
//! `measured` is `false` and `watts` is `None`.

use std::{fs, path::Path, time::Duration};

use serde::{Deserialize, Serialize};

use crate::exec;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PowerSensorReport {
    /// Measured system/package power draw in watts, when an actual sensor exists.
    pub watts: Option<f64>,
    /// True only when `watts` came from a real hardware sensor (RAPL, NUT UPS, or battery).
    pub measured: bool,
    /// `"rapl"`, `"ups"`, `"battery"`, or `"unavailable"`.
    pub source: String,
    /// Human-readable explanation of what was measured or why no reading exists.
    pub detail: String,
    /// Individual RAPL domains read on Linux, if any.
    pub rapl_domains: Vec<RaplDomain>,
    /// External NUT UPS status, if detected.
    pub ups: Option<UpsStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RaplDomain {
    pub name: String,
    pub watts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsStatus {
    pub name: String,
    pub model: Option<String>,
    /// Raw NUT status flags, e.g. `"OL"`, `"OB DISCHRG"`, `"OB LB"`.
    pub status: String,
    pub on_battery: bool,
    pub low_battery: bool,
    pub charge_percent: Option<f64>,
    pub runtime_secs: Option<u64>,
    pub load_percent: Option<f64>,
    pub real_power_watts: Option<f64>,
}

/// Probe live power sensors (RAPL + battery + NUT UPS) on the host.
pub async fn probe_host() -> PowerSensorReport {
    if cfg!(not(target_os = "linux")) {
        return PowerSensorReport {
            watts: None,
            measured: false,
            source: "unavailable".into(),
            detail: "RAPL and NUT UPS power sensors require a Linux host.".into(),
            rapl_domains: Vec::new(),
            ups: None,
        };
    }

    let rapl_domains = sample_rapl(Path::new("/sys/class/powercap")).await;
    let ups = probe_nut_ups().await;
    let battery_watts = read_battery_power(Path::new("/sys/class/power_supply"));

    // Prefer NUT UPS real power for whole-system draw, then RAPL package sum, then battery discharge.
    if let Some(u) = ups.as_ref()
        && let Some(w) = u.real_power_watts
    {
        return PowerSensorReport {
            watts: Some(round1(w)),
            measured: true,
            source: "ups".into(),
            detail: format!("Measured whole-system load via NUT UPS ({})", u.name),
            rapl_domains,
            ups,
        };
    }

    if !rapl_domains.is_empty() {
        let total: f64 = rapl_domains.iter().map(|d| d.watts).sum();
        return PowerSensorReport {
            watts: Some(round1(total)),
            measured: true,
            source: "rapl".into(),
            detail: format!(
                "Measured CPU package power via Intel/AMD RAPL ({} domain{})",
                rapl_domains.len(),
                if rapl_domains.len() == 1 { "" } else { "s" }
            ),
            rapl_domains,
            ups,
        };
    }

    if let Some(w) = battery_watts {
        return PowerSensorReport {
            watts: Some(round1(w)),
            measured: true,
            source: "battery".into(),
            detail: "Measured discharge power via laptop battery sysfs".into(),
            rapl_domains,
            ups,
        };
    }

    PowerSensorReport {
        watts: None,
        measured: false,
        source: "unavailable".into(),
        detail: "No RAPL powercap counter, battery power sensor, or NUT UPS reported on this host.".into(),
        rapl_domains,
        ups,
    }
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// Sample top-level RAPL package domains over a 250ms window to compute real watts.
async fn sample_rapl(powercap_root: &Path) -> Vec<RaplDomain> {
    let first = read_rapl_snapshot(powercap_root);
    if first.is_empty() {
        return Vec::new();
    }
    let dt_secs = 0.25_f64;
    tokio::time::sleep(Duration::from_millis(250)).await;
    let second = read_rapl_snapshot(powercap_root);

    let mut out = Vec::new();
    for (name, uj1, max_uj) in first {
        if let Some((_, uj2, _)) = second.iter().find(|(n, _, _)| n == &name) {
            let delta_uj = if *uj2 >= uj1 {
                *uj2 - uj1
            } else if max_uj > uj1 {
                (max_uj - uj1) + *uj2
            } else {
                continue;
            };
            let watts = (delta_uj as f64) / 1_000_000.0 / dt_secs;
            if watts.is_finite() && (0.0..=2000.0).contains(&watts) {
                out.push(RaplDomain { name, watts: round1(watts) });
            }
        }
    }
    out
}

fn read_rapl_snapshot(root: &Path) -> Vec<(String, u64, u64)> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut domains = Vec::new();
    for entry in entries.flatten() {
        let fname = entry.file_name().to_string_lossy().into_owned();
        // Top-level package domains are `intel-rapl:0`, `intel-rapl:1` (no second colon).
        if !fname.starts_with("intel-rapl:") || fname.matches(':').count() != 1 {
            continue;
        }
        let dir = entry.path();
        let Ok(uj_str) = fs::read_to_string(dir.join("energy_uj")) else {
            continue;
        };
        let Ok(uj) = uj_str.trim().parse::<u64>() else {
            continue;
        };
        let max_uj = fs::read_to_string(dir.join("max_energy_range_uj"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0);
        let name = fs::read_to_string(dir.join("name"))
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or(fname);
        domains.push((name, uj, max_uj));
    }
    domains.sort_by(|a, b| a.0.cmp(&b.0));
    domains
}

/// Read live battery power draw (microwatts -> watts) if exposed by Linux power_supply sysfs.
pub fn read_battery_power(power_supply_root: &Path) -> Option<f64> {
    let entries = fs::read_dir(power_supply_root).ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        let kind = fs::read_to_string(dir.join("type")).ok()?;
        if kind.trim() != "Battery" {
            continue;
        }
        if let Some(uw) = fs::read_to_string(dir.join("power_now"))
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|v| *v > 0.0)
        {
            return Some(uw / 1_000_000.0);
        }
        let current_ua = fs::read_to_string(dir.join("current_now"))
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok());
        let voltage_uv = fs::read_to_string(dir.join("voltage_now"))
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok());
        if let (Some(ua), Some(uv)) = (current_ua, voltage_uv)
            && ua > 0.0
            && uv > 0.0
        {
            return Some((ua * uv) / 1_000_000_000_000.0);
        }
    }
    None
}

async fn probe_nut_ups() -> Option<UpsStatus> {
    let list = exec::run("upsc", &["-l".into(), "localhost".into()], None, Duration::from_secs(3))
        .await
        .ok()?;
    if !list.success() {
        return None;
    }
    let first_name = list.stdout.lines().map(str::trim).find(|l| !l.is_empty())?;
    if !first_name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')) {
        return None;
    }
    let target = format!("{first_name}@localhost");
    let detail = exec::run("upsc", &[target], None, Duration::from_secs(3)).await.ok()?;
    if !detail.success() {
        return None;
    }
    Some(parse_upsc_output(first_name, &detail.stdout))
}

/// Pure parser for `upsc <name>@localhost` output.
pub fn parse_upsc_output(name: &str, text: &str) -> UpsStatus {
    let mut model = None;
    let mut status = String::new();
    let mut charge = None;
    let mut runtime = None;
    let mut load = None;
    let mut real_power = None;
    let mut nominal_power = None;

    for line in text.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match key {
            "ups.model" | "device.model" => {
                if model.is_none() && !val.is_empty() {
                    model = Some(val.to_owned());
                }
            }
            "ups.status" => status = val.to_owned(),
            "battery.charge" => charge = val.parse::<f64>().ok(),
            "battery.runtime" => runtime = val.parse::<u64>().ok(),
            "ups.load" => load = val.parse::<f64>().ok(),
            "ups.realpower" => real_power = val.parse::<f64>().ok(),
            "ups.realpower.nominal" => nominal_power = val.parse::<f64>().ok(),
            _ => {}
        }
    }

    let derived_watts = real_power.or_else(|| {
        if let (Some(l), Some(nom)) = (load, nominal_power) {
            Some(round1(nom * (l / 100.0)))
        } else {
            None
        }
    });
    let tokens: Vec<&str> = status.split_whitespace().collect();
    let on_battery = tokens.contains(&"OB");
    let low_battery = tokens.contains(&"LB");

    UpsStatus {
        name: name.to_owned(),
        model,
        status: if status.is_empty() { "UNKNOWN".into() } else { status },
        on_battery,
        low_battery,
        charge_percent: charge,
        runtime_secs: runtime,
        load_percent: load,
        real_power_watts: derived_watts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nut_upsc_on_battery_and_realpower() {
        let sample = "\
battery.charge: 42
battery.runtime: 840
device.model: Back-UPS ES 700G
ups.load: 25
ups.realpower.nominal: 405
ups.status: OB DISCHRG LB
";
        let ups = parse_upsc_output("apc", sample);
        assert_eq!(ups.name, "apc");
        assert_eq!(ups.model.as_deref(), Some("Back-UPS ES 700G"));
        assert!(ups.on_battery);
        assert!(ups.low_battery);
        assert_eq!(ups.charge_percent, Some(42.0));
        assert_eq!(ups.runtime_secs, Some(840));
        assert_eq!(ups.load_percent, Some(25.0));
        assert_eq!(ups.real_power_watts, Some(101.3));
    }

    #[test]
    fn parses_nut_upsc_direct_realpower() {
        let sample = "ups.model: CyberPower CP1500PFCLCD\nups.status: OL\nups.load: 12\nups.realpower: 68.4\nbattery.charge: 100\n";
        let ups = parse_upsc_output("cp", sample);
        assert!(!ups.on_battery);
        assert!(!ups.low_battery);
        assert_eq!(ups.real_power_watts, Some(68.4));
    }

    #[test]
    fn reads_synthetic_battery_power_sysfs() {
        let dir = std::env::temp_dir().join(format!("feather-bat-test-{}", std::process::id()));
        let bat = dir.join("BAT0");
        let _ = fs::create_dir_all(&bat);
        fs::write(bat.join("type"), "Battery\n").unwrap();
        fs::write(bat.join("power_now"), "14500000\n").unwrap();
        let watts = read_battery_power(&dir);
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(watts, Some(14.5));
    }
}
