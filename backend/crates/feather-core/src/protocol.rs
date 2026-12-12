//! The agent protocol: one request per connection, newline-delimited JSON.
//!
//! The client writes one [`Request`] line. The agent answers with one or more
//! [`Event`] lines and closes the connection after the final event (`output`,
//! `exit`, `ok`, `value` or `error`). A `terminal` request switches the
//! connection to a bidirectional session of [`TermIn`] / [`Event`] lines.

use serde::{Deserialize, Serialize};

use crate::{
    CoreError, firewall::FirewallConfig, networkd::InterfaceConfig, power::PowerProfileConfig, shares::Share,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub version: u32,
    pub op: Op,
}

/// Every action the agent can perform.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    /// Health check; answered with `value` = `{version, uid}`.
    Ping,
    /// Run a policy-checked program and return its captured output.
    Run {
        program: String,
        args: Vec<String>,
        #[serde(default)]
        stdin: Option<String>,
        timeout_secs: u64,
    },
    /// Run a policy-checked program, streaming its output line by line.
    Stream { program: String, args: Vec<String> },
    /// Render and apply Samba/NFS shares (validated again by the agent).
    ApplyShares { shares: Vec<Share> },
    /// Write a Feather networkd unit for one interface and reload it. The
    /// previous file is kept until [`Op::NetworkCommit`] or restored by
    /// [`Op::NetworkRestore`].
    NetworkApply { iface: String, config: InterfaceConfig },
    NetworkRestore { iface: String },
    NetworkCommit { iface: String },
    /// Save a WireGuard tunnel configuration (mode 0600, never overwrites).
    WireguardAdd { name: String, config: String },
    /// Stop the tunnel and delete its configuration.
    WireguardRemove { name: String },
    /// `reboot` or `poweroff`, after a short delay so the reply gets out.
    Power { action: PowerAction },
    /// Probe real device & power capabilities (DMI, lid, battery, firmware-attributes, watchdog, WoL).
    PowerProbe,
    /// Validate and apply a power & device profile (logind, sleep mask, watchdog, WoL, charge limit).
    PowerProfileApply { config: PowerProfileConfig },
    /// Validate with `nft -c`, back up, and apply nftables firewall rules.
    FirewallApply { config: FirewallConfig },
    FirewallRestore,
    FirewallCommit,
    /// List listening TCP/UDP sockets (`ss -ltnupH`) for the exposure monitor.
    ListSockets,
    /// Inspect RAUC A/B and recovery slot status.
    RaucStatus,
    /// Install a signed `.raucb` bundle into the inactive A/B slot (streamed).
    RaucInstall { bundle: String },
    /// Mark a RAUC slot (`good`, `bad`, or `active` for rollback).
    RaucMark { action: String, slot: String },
    /// Inspect Feather OS self-update host status, rollback slot, and last update result.
    FeatherUpdateStatus,
    /// Atomically install a verified Feather OS `.tar.gz` update archive and restart with health-check rollback.
    FeatherSelfUpdate {
        archive_path: String,
        #[serde(default)]
        expected_sha256: Option<String>,
        #[serde(default)]
        target_version: String,
    },
    /// Roll back `/usr/local/bin/{feather-daemon,feather-agent,feather}` to the saved rollback snapshot.
    FeatherRollback,
    /// Run Feather Rescue boot health checks (optionally marking booted slot good).
    RescueHealthCheck { mark_good: bool },
    /// Reset Feather networkd overrides back to DHCP.
    RecoveryResetNetwork,
    /// Generate a redacted diagnostic support bundle.
    RecoverySupportBundle,
    /// Snapshot or exchange stopped, stack-owned data directories.
    AppCheckpoint { stack: String, restore: bool },
    /// Initialize a restic repository and store its keyfile root-only.
    BackupInit { key_id: String, kind: String, target: String, password: String },
    /// Run a restic backup + retention prune (streamed).
    BackupRun {
        key_id: String,
        kind: String,
        target: String,
        sources: Vec<String>,
        #[serde(default)]
        app_aware: bool,
        keep_daily: u32,
        keep_weekly: u32,
        keep_monthly: u32,
    },
    /// Verify repository integrity via `restic check --read-data-subset` (streamed).
    BackupVerify { key_id: String, kind: String, target: String, subset_percent: u8 },
    /// List snapshots in a restic repository.
    BackupSnapshots { key_id: String, kind: String, target: String },
    /// Restore a snapshot (or run an isolated restore drill) (streamed).
    BackupRestore {
        key_id: String,
        kind: String,
        target: String,
        snapshot_id: String,
        target_dir: String,
        is_drill: bool,
        #[serde(default)]
        cursor: Option<u64>,
    },
    /// Probe live RAPL CPU package power, battery power, and NUT UPS status (M6).
    PowerSensorsProbe,
    /// Why the previous boot ended (read-only: journal + pstore).
    BootReport,
    /// Mount the grab-and-go drive (by filesystem UUID) and write its README.
    GrabAndGoPrepare { uuid: String },
    /// Flush and unmount the grab-and-go drive.
    GrabAndGoEject { uuid: String },
    /// Format & mount a non-ZFS storage adapter volume (Btrfs, ext4, XFS, mergerfs+SnapRAID) (M7).
    StorageAdapterFormat { request: crate::storage_adapters::FormatVolumeRequest },
    /// Create and open a LUKS2 encrypted data volume (M7).
    LuksDataFormat { name: String, device: String, passphrase: String },
    /// Unlock a LUKS2 encrypted data volume (M7).
    LuksDataUnlock { name: String, device: String, passphrase: String },
    /// Unmount and lock a LUKS2 encrypted data volume (M7).
    LuksDataLock { name: String },
    /// Probe KVM/libvirt/Incus, PCI GPUs, IOMMU, and systemd-sysext modules (M8).
    VirtProbe,
    /// Create a KVM VM qcow2 disk and libvirt domain (M8).
    VirtCreate { spec: crate::virt::VmSpec },
    /// Control a KVM VM (`start`, `shutdown`, `destroy`, `reboot`, `undefine`) (M8).
    VirtAction { name: String, action: String },
    /// Merge or unmerge a signed systemd-sysext module (M8).
    SysextToggle { name: String, enable: bool },
    /// Interactive host shell on a pseudo-terminal.
    Terminal { cols: u16, rows: u16 },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PowerAction {
    Reboot,
    Poweroff,
}

impl Op {
    /// Short name for logs and audit.
    pub fn name(&self) -> String {
        match self {
            Op::Ping => "ping".into(),
            Op::Run { program, args, .. } | Op::Stream { program, args } => {
                format!("run {program} {}", args.first().map(String::as_str).unwrap_or(""))
            }
            Op::ApplyShares { shares } => format!("apply_shares ({})", shares.len()),
            Op::NetworkApply { iface, .. } => format!("network_apply {iface}"),
            Op::NetworkRestore { iface } => format!("network_restore {iface}"),
            Op::NetworkCommit { iface } => format!("network_commit {iface}"),
            Op::WireguardAdd { name, .. } => format!("wireguard_add {name}"),
            Op::WireguardRemove { name } => format!("wireguard_remove {name}"),
            Op::Power { action } => format!("power {action:?}"),
            Op::PowerProbe => "power_probe".into(),
            Op::PowerProfileApply { .. } => "power_profile_apply".into(),
            Op::FirewallApply { .. } => "firewall_apply".into(),
            Op::FirewallRestore => "firewall_restore".into(),
            Op::FirewallCommit => "firewall_commit".into(),
            Op::ListSockets => "list_sockets".into(),
            Op::RaucStatus => "rauc_status".into(),
            Op::RaucInstall { .. } => "rauc_install".into(),
            Op::RaucMark { action, slot } => format!("rauc_mark {action} {slot}"),
            Op::FeatherUpdateStatus => "feather_update_status".into(),
            Op::FeatherSelfUpdate { target_version, .. } => format!("feather_self_update {target_version}"),
            Op::FeatherRollback => "feather_rollback".into(),
            Op::RescueHealthCheck { .. } => "rescue_health_check".into(),
            Op::RecoveryResetNetwork => "recovery_reset_network".into(),
            Op::RecoverySupportBundle => "recovery_support_bundle".into(),
            Op::AppCheckpoint { stack,restore } => format!("app_checkpoint {stack} restore={restore}"),
            Op::BackupInit { key_id, .. } => format!("backup_init {key_id}"),
            Op::BackupRun { key_id, .. } => format!("backup_run {key_id}"),
            Op::BackupVerify { key_id, .. } => format!("backup_verify {key_id}"),
            Op::BackupSnapshots { key_id, .. } => format!("backup_snapshots {key_id}"),
            Op::BackupRestore { key_id, is_drill, .. } => {
                if *is_drill { format!("backup_drill {key_id}") } else { format!("backup_restore {key_id}") }
            }
            Op::PowerSensorsProbe => "power_sensors_probe".into(),
            Op::BootReport => "boot_report".into(),
            Op::GrabAndGoPrepare { .. } => "grab_and_go_prepare".into(),
            Op::GrabAndGoEject { .. } => "grab_and_go_eject".into(),
            Op::StorageAdapterFormat { request } => format!("storage_adapter_format {} ({})", request.name, request.adapter),
            Op::LuksDataFormat { name, .. } => format!("luks_data_format {name}"),
            Op::LuksDataUnlock { name, .. } => format!("luks_data_unlock {name}"),
            Op::LuksDataLock { name } => format!("luks_data_lock {name}"),
            Op::VirtProbe => "virt_probe".into(),
            Op::VirtCreate { spec } => format!("virt_create {}", spec.name),
            Op::VirtAction { name, action } => format!("virt_{action} {name}"),
            Op::SysextToggle { name, enable } => format!("sysext_{} {name}", if *enable { "merge" } else { "unmerge" }),
            Op::Terminal { .. } => "terminal".into(),
        }
    }
}

/// Agent → client messages.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// A line of output from a streamed program (`stream` is stdout or stderr).
    Line { stream: String, text: String },
    /// Final event of `run`.
    Output { code: i32, stdout: String, stderr: String },
    /// Final event of `stream` and `terminal`.
    Exit { code: i32 },
    /// Final event of an action without output.
    Ok,
    /// Final event carrying a JSON result.
    Value { value: serde_json::Value },
    /// Terminal output, base64 encoded.
    TermOut { data: String },
    /// Final event of a failed operation.
    Error { error: CoreError },
}

impl Event {
    pub fn is_final(&self) -> bool {
        !matches!(self, Event::Line { .. } | Event::TermOut { .. })
    }
}

/// Client → agent messages during a terminal session.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum TermIn {
    /// Keyboard input, base64 encoded.
    Input { data: String },
    Resize { cols: u16, rows: u16 },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_format_is_stable() {
        let req = Request { version: 1, op: Op::Run { program: "zpool".into(), args: vec!["list".into()], stdin: None, timeout_secs: 15 } };
        let text = serde_json::to_string(&req).unwrap();
        assert_eq!(text, r#"{"version":1,"op":{"op":"run","program":"zpool","args":["list"],"stdin":null,"timeout_secs":15}}"#);
        let back: Request = serde_json::from_str(&text).unwrap();
        assert!(matches!(back.op, Op::Run { .. }));
        let ev = Event::Error { error: CoreError::forbidden("no") };
        assert_eq!(serde_json::to_string(&ev).unwrap(), r#"{"event":"error","error":{"kind":"forbidden","message":"no"}}"#);
    }
}
