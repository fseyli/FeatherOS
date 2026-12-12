//! Transactional A/B OS updates (RAUC), boot-slot inspection, Feather Rescue
//! boot health checks, and redacted support-bundle recovery tools (M4).
//!
//! Never fabricates RAUC slot status or claims rollback/updates succeeded on
//! systems without RAUC. All external tools are executed strictly via argv.

use std::{path::Path, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::{CoreError, exec, protocol::Event};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SlotInfo {
    /// e.g. `"rootfs.0"`, `"rootfs.1"`, `"recovery.0"`
    pub name: String,
    pub class: String,
    pub device: String,
    /// `"A"`, `"B"`, or `None` for recovery
    pub bootname: Option<String>,
    /// `"booted"`, `"inactive"`, `"active"`
    pub state: String,
    /// `"good"`, `"bad"`, `"unknown"`
    pub boot_status: String,
    pub bundle_version: Option<String>,
    pub installed_timestamp: Option<String>,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RaucStatus {
    pub available: bool,
    pub compatible: Option<String>,
    pub booted_slot: Option<String>,
    pub primary_slot: Option<String>,
    pub slots: Vec<SlotInfo>,
    pub note: Option<String>,
}

/// Validate a `.raucb` bundle path or HTTPS URL before passing it to `rauc install`.
pub fn validate_bundle_ref(bundle: &str) -> Result<(), CoreError> {
    let b = bundle.trim();
    if b.is_empty() || b.len() > 512 || b.chars().any(|c| c.is_control() || c == ';') {
        return Err(CoreError::bad("invalid update bundle reference"));
    }
    if b.starts_with("https://") {
        if !b.ends_with(".raucb") {
            return Err(CoreError::bad("remote bundle URL must end with .raucb"));
        }
        return Ok(());
    }
    if b.starts_with('/') {
        if b.split('/').any(|p| p == "..") {
            return Err(CoreError::bad("bundle path may not contain `..`"));
        }
        if !(b.starts_with("/DATA/") || b.starts_with("/var/lib/featheros/") || b.starts_with("/tmp/")) {
            return Err(CoreError::forbidden(
                "local bundle must reside under /DATA/, /var/lib/featheros/, or /tmp/",
            ));
        }
        if !b.ends_with(".raucb") {
            return Err(CoreError::bad("local bundle file must have the .raucb extension"));
        }
        return Ok(());
    }
    Err(CoreError::bad("bundle must be an https:// URL or an absolute .raucb path"))
}

/// Parse real `rauc status --output-format=json` output into structured A/B slots.
pub fn parse_rauc_status_json(json_str: &str) -> Result<RaucStatus, String> {
    let v: Value = serde_json::from_str(json_str).map_err(|e| format!("cannot parse rauc JSON: {e}"))?;
    let compatible = v.get("compatible").and_then(Value::as_str).map(str::to_owned);
    let booted_slot = v.get("booted").and_then(Value::as_str).map(str::to_owned);
    let primary_slot = v.get("boot_primary").and_then(Value::as_str).map(str::to_owned);

    let mut slots = Vec::new();
    if let Some(arr) = v.get("slots").and_then(Value::as_array) {
        for item in arr {
            let Some(obj) = item.as_object() else { continue };
            for (slot_name, meta) in obj {
                let class = meta.get("class").and_then(Value::as_str).unwrap_or("rootfs").to_owned();
                let device = meta.get("device").and_then(Value::as_str).unwrap_or("").to_owned();
                let bootname = meta.get("bootname").and_then(Value::as_str).map(str::to_owned);
                let state = meta.get("state").and_then(Value::as_str).unwrap_or("inactive").to_owned();
                let boot_status = meta
                    .get("boot_status")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_owned();
                let bundle_version = meta
                    .pointer("/slot_status/bundle/version")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let installed_timestamp = meta
                    .pointer("/slot_status/installed/timestamp")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let sha256 = meta
                    .pointer("/slot_status/checksum/sha256")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                slots.push(SlotInfo {
                    name: slot_name.clone(),
                    class,
                    device,
                    bootname,
                    state,
                    boot_status,
                    bundle_version,
                    installed_timestamp,
                    sha256,
                });
            }
        }
    }
    slots.sort_by(|a, b| a.name.cmp(&b.name));

    Ok(RaucStatus {
        available: true,
        compatible,
        booted_slot,
        primary_slot,
        slots,
        note: None,
    })
}

pub async fn probe_rauc_status() -> RaucStatus {
    if cfg!(not(target_os = "linux")) {
        return RaucStatus {
            available: false,
            compatible: None,
            booted_slot: None,
            primary_slot: None,
            slots: Vec::new(),
            note: Some(format!(
                "RAUC A/B slot status requires a Feather OS Linux image (running on {}).",
                std::env::consts::OS
            )),
        };
    }
    match exec::run("rauc", &["status".into(), "--output-format=json".into()], None, Duration::from_secs(10)).await {
        Ok(out) if out.code == 0 => match parse_rauc_status_json(&out.stdout) {
            Ok(st) => st,
            Err(e) => RaucStatus {
                available: false,
                compatible: None,
                booted_slot: None,
                primary_slot: None,
                slots: Vec::new(),
                note: Some(e),
            },
        },
        Ok(out) => RaucStatus {
            available: false,
            compatible: None,
            booted_slot: None,
            primary_slot: None,
            slots: Vec::new(),
            note: Some(format!("rauc status unavailable: {}", out.stderr.trim())),
        },
        Err(err) => RaucStatus {
            available: false,
            compatible: None,
            booted_slot: None,
            primary_slot: None,
            slots: Vec::new(),
            note: Some(err.message),
        },
    }
}

pub async fn rauc_install_stream(bundle: &str, tx: &mpsc::Sender<Event>) -> Result<i32, CoreError> {
    validate_bundle_ref(bundle)?;
    if cfg!(not(target_os = "linux")) {
        return Err(CoreError::unavailable("RAUC A/B bundle installation requires Linux"));
    }
    exec::stream("rauc", &["install".into(), bundle.trim().into()], tx).await
}

pub async fn rauc_mark(action: &str, slot: &str) -> Result<(), CoreError> {
    if !matches!(action, "good" | "bad" | "active") {
        return Err(CoreError::bad("mark action must be `good`, `bad`, or `active`"));
    }
    if !matches!(slot, "booted" | "other" | "rootfs.0" | "rootfs.1") {
        return Err(CoreError::bad("slot must be `booted`, `other`, `rootfs.0`, or `rootfs.1`"));
    }
    if cfg!(not(target_os = "linux")) {
        return Err(CoreError::unavailable("RAUC slot marking requires Linux"));
    }
    let verb = format!("mark-{action}");
    let out = exec::run("rauc", &["status".into(), verb, slot.into()], None, Duration::from_secs(15)).await?;
    if out.code == 0 {
        Ok(())
    } else {
        Err(CoreError::internal(format!("rauc status mark-{action} failed: {}", out.stderr.trim())))
    }
}

// ---------------------------------------------------------------------------
// Feather Rescue boot health check & recovery tools
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RescueCheckItem {
    pub id: String,
    pub label: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RescueHealthReport {
    pub healthy: bool,
    pub marked_good: bool,
    pub checks: Vec<RescueCheckItem>,
}

pub async fn run_rescue_health_check(mark_good_if_healthy: bool) -> RescueHealthReport {
    let mut checks = Vec::new();

    // 1. Agent alive (always true if running inside ops)
    checks.push(RescueCheckItem {
        id: "agent".into(),
        label: "Feather agent responsive".into(),
        ok: true,
        detail: format!("feather-core {}", env!("CARGO_PKG_VERSION")),
    });

    // 2. Linux systemd checks
    if cfg!(target_os = "linux") {
        for (id, unit, label) in [
            ("web", "featheros.service", "Feather web service active"),
            ("network", "systemd-networkd.service", "Network daemon active"),
        ] {
            let active = exec::run("systemctl", &["is-active".into(), "--quiet".into(), unit.into()], None, Duration::from_secs(5))
                .await
                .is_ok_and(|o| o.code == 0);
            checks.push(RescueCheckItem {
                id: id.into(),
                label: label.into(),
                ok: active,
                detail: if active { format!("{unit} is active") } else { format!("{unit} is not active") },
            });
        }
    } else {
        checks.push(RescueCheckItem {
            id: "platform".into(),
            label: "Linux systemd service checks".into(),
            ok: true,
            detail: format!("Skipped on {} dev host", std::env::consts::OS),
        });
    }

    let healthy = checks.iter().all(|c| c.ok);
    let mut marked_good = false;
    if healthy && mark_good_if_healthy && cfg!(target_os = "linux") {
        match rauc_mark("good", "booted").await {
            Ok(()) => marked_good = true,
            // Keep the reason: a slot that never gets marked good falls back on the next boot.
            Err(e) => checks.push(RescueCheckItem {
                id: "mark_good".into(),
                label: "Booted slot marked good".into(),
                ok: false,
                detail: e.message,
            }),
        }
    }

    RescueHealthReport { healthy, marked_good, checks }
}

/// Reset all Feather-managed network overrides back to DHCP so a misconfigured host recovers.
pub async fn reset_network_to_dhcp() -> Result<Vec<String>, CoreError> {
    if cfg!(not(target_os = "linux")) {
        return Err(CoreError::unavailable("network reset requires Linux systemd-networkd"));
    }
    let mut removed = Vec::new();
    let dir = Path::new(crate::networkd::NETWORKD_DIR);
    if let Ok(mut rd) = tokio::fs::read_dir(dir).await {
        while let Ok(Some(entry)) = rd.next_entry().await {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("10-feather-")
                && name.ends_with(".network")
                && tokio::fs::remove_file(entry.path()).await.is_ok()
            {
                removed.push(name);
            }
        }
    }
    let _ = exec::run("networkctl", &["reload".into()], None, Duration::from_secs(10)).await;
    Ok(removed)
}

/// Redact secrets (passwords, JWT secrets, Bearer tokens, private key blocks) from diagnostic text.
pub fn redact_secrets(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_pem_key = false;
    for line in raw.lines() {
        let lower = line.to_ascii_lowercase();
        if line.contains("BEGIN") && line.contains("PRIVATE KEY") {
            in_pem_key = true;
            out.push_str("[REDACTED PRIVATE KEY]\n");
            continue;
        }
        if in_pem_key {
            if line.contains("END") && line.contains("PRIVATE KEY") {
                in_pem_key = false;
            }
            continue;
        }
        if lower.contains("password")
            || lower.contains("secret")
            || lower.contains("authorization: bearer")
            || lower.contains("fth_")
            || lower.contains("privatekey")
            || lower.contains(['/', '\\', '@', '%', '?'])
            || ["token", "authorization", "cookie", "bearer", "credential", "passphrase",
                "api_key", "apikey", "api-key", "jwt", "fmt_", "enc:v1:", "session", "pwd="]
                .iter().any(|key| lower.contains(key))
        {
            out.push_str("[REDACTED SENSITIVE LINE]\n");
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Build a redacted text support bundle (boot logs, RAUC status, disk layout).
pub async fn build_support_bundle() -> String {
    let mut sections = Vec::new();
    sections.push(format!(
        "=== Feather OS Support Bundle ===\nversion: {}\nplatform: {} / {}\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    ));

    let rauc = probe_rauc_status().await;
    sections.push(format!(
        "=== RAUC A/B Status ===\n{}\n",
        format_args!("Available: {}. Slots: {}",rauc.available,rauc.slots.len())
    ));

    if cfg!(target_os = "linux") {
        for (title, prog, args) in [
            // Count boot errors without exporting arbitrary application messages.
            ("Boot errors", "journalctl", vec!["-b","-p","err","-n","200","--no-pager","-o","cat"]),
            ("Block Devices", "lsblk", vec!["-o", "KNAME,SIZE,FSTYPE"]),
            ("Failed Units", "systemctl", vec!["--failed", "--no-pager"]),
        ] {
            let owned: Vec<String> = args.into_iter().map(str::to_owned).collect();
            let text = match exec::run(prog, &owned, None, Duration::from_secs(10)).await {
                Ok(out) if out.code == 0 && prog == "lsblk" => out.stdout,
                Ok(out) if out.code == 0 => format!("{} lines",out.stdout.lines().count()),
                _ => "unavailable".into(),
            };
            sections.push(format!("=== {title} ===\n{text}\n"));
        }
    } else {
        sections.push("=== Linux System Logs ===\nNot available on non-Linux host.\n".into());
    }

    redact_secrets(&sections.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rauc_json_status() {
        let sample = r#"{
          "compatible": "feather-os-x86_64",
          "booted": "A",
          "boot_primary": "rootfs.0",
          "slots": [
            {"rootfs.0": {"class":"rootfs","device":"/dev/nvme0n1p2","bootname":"A","state":"booted","boot_status":"good",
              "slot_status":{"bundle":{"version":"1.0.0"},"installed":{"timestamp":"2026-11-28T04:00:00Z"},"checksum":{"sha256":"abc123"}}}},
            {"rootfs.1": {"class":"rootfs","device":"/dev/nvme0n1p3","bootname":"B","state":"inactive","boot_status":"bad",
              "slot_status":{"bundle":{"version":"1.1.0"}}}}
          ]
        }"#;
        let st = parse_rauc_status_json(sample).unwrap();
        assert!(st.available);
        assert_eq!(st.booted_slot.as_deref(), Some("A"));
        assert_eq!(st.slots.len(), 2);
        assert_eq!(st.slots[0].boot_status, "good");
        assert_eq!(st.slots[0].bundle_version.as_deref(), Some("1.0.0"));
        assert_eq!(st.slots[1].boot_status, "bad");
    }

    #[test]
    fn validates_bundle_references_strictly() {
        assert!(validate_bundle_ref("https://releases.featheros.org/feather-1.1.0.raucb").is_ok());
        assert!(validate_bundle_ref("/DATA/Downloads/feather-1.1.0.raucb").is_ok());
        assert!(validate_bundle_ref("/etc/passwd").is_err());
        assert!(validate_bundle_ref("/DATA/../etc/bad.raucb").is_err());
        assert!(validate_bundle_ref("http://insecure.example/x.raucb").is_err());
        assert!(validate_bundle_ref("/DATA/a.raucb;rm -rf /").is_err());
    }

    #[test]
    fn redacts_secrets_from_support_bundle() {
        let raw = "normal log line\nAuthorization: Bearer fth_1234_secret\n-----BEGIN PRIVATE KEY-----\nabcdef\n-----END PRIVATE KEY-----\nafter line\n";
        let clean = redact_secrets(raw);
        assert!(clean.contains("normal log line"));
        assert!(clean.contains("after line"));
        assert!(!clean.contains("fth_1234"));
        assert!(!clean.contains("abcdef"));
        for line in ["path=/DATA/Private/PRIVATE", "Cookie: auth=PRIVATE","api-key=PRIVATE",
            "https://owner:PRIVATE@server", "Bearer PRIVATE", "C:\\Users\\PRIVATE", "passphrase=PRIVATE"] {
            assert!(!redact_secrets(line).contains("PRIVATE"));
        }
    }
}
