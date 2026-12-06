//! Installer disk discovery, classification, existing pool/OS detection,
//! physical blink identify, and pre-write safety revalidation.

use std::time::Duration;

use feather_core::{
    CoreError,
    disks::{Disk, parse_lsblk, parse_smart},
    exec,
    names::valid_device_path,
};
use serde::{Deserialize, Serialize};

/// Minimum system disk capacity (16 GB): 512M ESP + 4G A + 4G B + 1.5G Recovery + ~6G state.
pub const MIN_SYSTEM_DISK_BYTES: u64 = 16 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskCandidate {
    pub disk: Disk,
    /// "candidate" | "protected_data" | "installer_media" | "too_small"
    pub role: String,
    pub recommended: bool,
    pub existing_os: Option<String>,
    pub existing_feather: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportablePool {
    pub name: String,
    pub state: String,
    pub disks: Vec<String>,
    pub total_bytes: Option<u64>,
    pub action: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExistingFeatherInstall {
    pub disk_name: String,
    pub disk_model: Option<String>,
    pub disk_serial: Option<String>,
    pub disk_by_id: Option<String>,
    pub state_partition: Option<String>,
    pub version_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskInventory {
    pub available: bool,
    pub note: Option<String>,
    pub disks: Vec<DiskCandidate>,
    pub importable_pools: Vec<ImportablePool>,
    pub existing_feather: Option<ExistingFeatherInstall>,
}

/// Probe real disks on Linux (`lsblk`, `smartctl`, `zpool import`).
/// On non-Linux hosts returns an honest unavailable inventory without fake disks.
pub async fn scan_disks() -> DiskInventory {
    if cfg!(not(target_os = "linux")) {
        return DiskInventory {
            available: false,
            note: Some(format!(
                "Real block-device scanning requires Linux (`lsblk` / `smartctl`). Running on {} host.",
                std::env::consts::OS
            )),
            disks: Vec::new(),
            importable_pools: Vec::new(),
            existing_feather: None,
        };
    }

    let raw = match run_lsblk().await {
        Ok(s) => s,
        Err(err) => {
            return DiskInventory {
                available: false,
                note: Some(err.message),
                disks: Vec::new(),
                importable_pools: Vec::new(),
                existing_feather: None,
            };
        }
    };

    let mut parsed = match parse_lsblk(&raw) {
        Ok(d) => d,
        Err(err) => {
            return DiskInventory {
                available: false,
                note: Some(err),
                disks: Vec::new(),
                importable_pools: Vec::new(),
                existing_feather: None,
            };
        }
    };

    // Enrich SMART summaries (non-waking `-n standby`).
    for disk in &mut parsed {
        if valid_device_path(&disk.path)
            && let Ok(out) = exec::run(
                "smartctl",
                &["-j".into(), "-a".into(), "-n".into(), "standby".into(), disk.path.clone()],
                None,
                Duration::from_secs(6),
            )
            .await
        {
            disk.smart = parse_smart(&out.stdout);
        }
    }

    let installer_disk = detect_installer_medium_disk();
    let importable_pools = scan_importable_pools().await;
    classify_inventory(parsed, installer_disk.as_deref(), importable_pools)
}

async fn run_lsblk() -> Result<String, CoreError> {
    let cols_with_id = "NAME,PATH,SIZE,TYPE,FSTYPE,MOUNTPOINT,UUID,MODEL,SERIAL,ROTA,TRAN,RM,LABEL,ID-LINK";
    let args = vec!["-J".into(), "-b".into(), "-o".into(), cols_with_id.into()];
    let out = exec::run("lsblk", &args, None, Duration::from_secs(10)).await?;
    if out.code == 0 {
        return Ok(out.stdout);
    }
    let cols_fallback = "NAME,PATH,SIZE,TYPE,FSTYPE,MOUNTPOINT,UUID,MODEL,SERIAL,ROTA,TRAN,RM,LABEL";
    let out2 = exec::run(
        "lsblk",
        &["-J".into(), "-b".into(), "-o".into(), cols_fallback.into()],
        None,
        Duration::from_secs(10),
    )
    .await?;
    if out2.code == 0 {
        Ok(out2.stdout)
    } else {
        Err(CoreError::internal(format!("lsblk failed: {}", out2.stderr.trim())))
    }
}

/// Detect which whole disk backs the live installer ISO / USB (`/run/live/medium`, `/cdrom`, or `/`).
fn detect_installer_medium_disk() -> Option<String> {
    let mounts = std::fs::read_to_string("/proc/mounts").ok()?;
    for target in ["/run/live/medium", "/lib/live/mount/medium", "/cdrom", "/"] {
        for line in mounts.lines() {
            let mut parts = line.split_whitespace();
            let Some(dev) = parts.next() else { continue };
            let Some(mp) = parts.next() else { continue };
            if mp == target && dev.starts_with("/dev/") {
                return strip_partition_suffix(dev.trim_start_matches("/dev/"));
            }
        }
    }
    None
}

fn strip_partition_suffix(dev_name: &str) -> Option<String> {
    if dev_name.starts_with("nvme") || dev_name.starts_with("mmcblk") {
        // nvme0n1p1 -> nvme0n1
        if let Some((base, rest)) = dev_name.rsplit_once('p')
            && !rest.is_empty()
            && rest.chars().all(|c| c.is_ascii_digit())
        {
            return Some(base.to_owned());
        }
        return Some(dev_name.to_owned());
    }
    let base = dev_name.trim_end_matches(|c: char| c.is_ascii_digit());
    if base.is_empty() { None } else { Some(base.to_owned()) }
}

/// Classify discovered disks into ranked system candidates vs protected data/installer media.
pub fn classify_inventory(
    disks: Vec<Disk>,
    installer_disk_name: Option<&str>,
    importable_pools: Vec<ImportablePool>,
) -> DiskInventory {
    let mut existing_feather = None;
    let mut candidates: Vec<DiskCandidate> = Vec::new();

    for disk in disks {
        let is_installer = installer_disk_name.is_some_and(|n| n == disk.name)
            || disk.partitions.iter().any(|p| {
                p.mountpoint
                    .as_deref()
                    .is_some_and(|m| m.starts_with("/run/live") || m.starts_with("/cdrom"))
            });

        let has_feather = disk.partitions.iter().any(|p| {
            p.label
                .as_deref()
                .is_some_and(|l| l.eq_ignore_ascii_case("feather-a") || l.eq_ignore_ascii_case("feather-state"))
        });
        let has_windows = disk.partitions.iter().any(|p| p.fstype.as_deref() == Some("ntfs"));

        if has_feather && existing_feather.is_none() {
            let state_part = disk
                .partitions
                .iter()
                .find(|p| p.label.as_deref().is_some_and(|l| l.eq_ignore_ascii_case("feather-state")))
                .map(|p| p.path.clone());
            existing_feather = Some(ExistingFeatherInstall {
                disk_name: disk.name.clone(),
                disk_model: disk.model.clone(),
                disk_serial: disk.serial.clone(),
                disk_by_id: disk.by_id.clone(),
                state_partition: state_part,
                version_hint: Some("Feather OS".into()),
            });
        }

        let existing_os = if has_feather {
            Some("Feather OS".into())
        } else if has_windows {
            Some("Windows".into())
        } else if disk.usage == "formatted" {
            Some("Existing data / OS".into())
        } else {
            None
        };

        let (role, reason) = if is_installer {
            ("installer_media".into(), "This installer medium — never offered as a target".into())
        } else if disk.usage == "zfs" || disk.pool.is_some() {
            let pool = disk.pool.as_deref().unwrap_or("existing");
            (
                "protected_data".into(),
                format!("ZFS pool “{pool}” — protected, never touched by the installer"),
            )
        } else if disk.size < MIN_SYSTEM_DISK_BYTES {
            (
                "too_small".into(),
                "Smaller than the 16 GB minimum required for A/B system slots + recovery".into(),
            )
        } else if has_feather {
            ("candidate".into(), "Holds an existing Feather OS install · settings can be preserved".into())
        } else if disk.usage == "free" {
            ("candidate".into(), "Empty drive · ready for Feather OS".into())
        } else {
            (
                "candidate".into(),
                format!("{} partition(s) · choosing it erases existing contents", disk.partitions.len()),
            )
        };

        candidates.push(DiskCandidate {
            disk,
            role,
            recommended: false,
            existing_os,
            existing_feather: has_feather,
            reason,
        });
    }

    // Rank candidates: existing Feather > free NVMe/SSD > non-removable > others.
    candidates.sort_by_key(|c| {
        let role_rank = match c.role.as_str() {
            "candidate" => 0,
            "protected_data" => 1,
            "too_small" => 2,
            _ => 3,
        };
        let speed_rank = match c.disk.kind.as_str() {
            "nvme" => 0,
            "ssd" => 1,
            "hdd" => 2,
            _ => 3,
        };
        let clean_rank = if c.existing_feather {
            0
        } else if c.disk.usage == "free" {
            1
        } else {
            2
        };
        let rm_rank = usize::from(c.disk.removable);
        (role_rank, rm_rank, clean_rank, speed_rank, c.disk.size)
    });

    if let Some(best) = candidates.iter_mut().find(|c| c.role == "candidate" && !c.disk.removable) {
        best.recommended = true;
    } else if let Some(best) = candidates.iter_mut().find(|c| c.role == "candidate") {
        best.recommended = true;
    }

    DiskInventory {
        available: true,
        note: None,
        disks: candidates,
        importable_pools,
        existing_feather,
    }
}

async fn scan_importable_pools() -> Vec<ImportablePool> {
    let Ok(out) = exec::run("zpool", &["import".into()], None, Duration::from_secs(10)).await else {
        return Vec::new();
    };
    parse_zpool_import(&out.stdout)
}

/// Parse read-only `zpool import` output into structured pools.
pub fn parse_zpool_import(stdout: &str) -> Vec<ImportablePool> {
    let mut pools = Vec::new();
    let mut cur: Option<ImportablePool> = None;

    for raw in stdout.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("pool:") {
            if let Some(p) = cur.take() {
                pools.push(p);
            }
            cur = Some(ImportablePool {
                name: rest.trim().to_owned(),
                state: "UNKNOWN".into(),
                disks: Vec::new(),
                total_bytes: None,
                action: None,
            });
        } else if let Some(rest) = line.strip_prefix("state:") {
            if let Some(p) = cur.as_mut() {
                p.state = rest.trim().to_owned();
            }
        } else if let Some(rest) = line.strip_prefix("action:") {
            if let Some(p) = cur.as_mut() {
                p.action = Some(rest.trim().to_owned());
            }
        } else if let Some(p) = cur.as_mut() {
            let first = line.split_whitespace().next().unwrap_or("");
            if (first.starts_with("ata-")
                || first.starts_with("nvme-")
                || first.starts_with("wwn-")
                || first.starts_with("scsi-")
                || first.starts_with("sd")
                || first.starts_with("vd"))
                && !matches!(first, "raidz1-0" | "raidz2-0" | "mirror-0")
                && line.contains("ONLINE")
            {
                p.disks.push(first.to_owned());
            }
        }
    }
    if let Some(p) = cur {
        pools.push(p);
    }
    pools
}

/// Immediately before any destructive write, re-read live `lsblk` and verify the target
/// disk still has the exact `by_id`, `serial`, and byte size, and is not mounted or a ZFS member.
pub async fn revalidate_target_disk(
    expected_by_id: &str,
    expected_serial: &str,
    expected_size: u64,
) -> Result<Disk, CoreError> {
    if !valid_device_path(expected_by_id) {
        return Err(CoreError::bad("invalid target device path"));
    }
    if expected_serial.trim().is_empty() {
        return Err(CoreError::bad("target disk serial is required for safe installation"));
    }
    let inv = scan_disks().await;
    if !inv.available {
        return Err(CoreError::unavailable(
            inv.note.unwrap_or_else(|| "cannot inspect target disks on this platform".into()),
        ));
    }
    let candidate = inv
        .disks
        .into_iter()
        .find(|c| c.disk.by_id.as_deref() == Some(expected_by_id) || c.disk.path == expected_by_id)
        .ok_or_else(|| CoreError::conflict(format!("target disk `{expected_by_id}` is no longer present")))?;

    if candidate.role != "candidate" {
        return Err(CoreError::forbidden(format!(
            "refusing to write to `{}`: {}",
            candidate.disk.name, candidate.reason
        )));
    }
    let actual_serial = candidate.disk.serial.as_deref().unwrap_or("");
    if actual_serial != expected_serial {
        return Err(CoreError::conflict(format!(
            "disk serial changed before write (expected `{expected_serial}`, found `{actual_serial}`)"
        )));
    }
    if candidate.disk.size != expected_size {
        return Err(CoreError::conflict(format!(
            "disk size changed before write (expected {expected_size}, found {})",
            candidate.disk.size
        )));
    }
    if candidate.disk.partitions.iter().any(|p| p.mountpoint.is_some()) {
        return Err(CoreError::conflict("a partition on the target disk is currently mounted"));
    }
    Ok(candidate.disk)
}

/// Blink a physical disk's activity LED (via `ledctl` when available, or safe read-only bursts).
pub async fn blink_disk(device_path: &str) -> Result<String, CoreError> {
    if !valid_device_path(device_path) {
        return Err(CoreError::bad("invalid device path"));
    }
    if cfg!(not(target_os = "linux")) {
        return Err(CoreError::unavailable("disk LED blink is only supported on Linux"));
    }
    if let Ok(out) = exec::run("ledctl", &[format!("locate={device_path}")], None, Duration::from_secs(5)).await
        && out.code == 0
    {
        let dev = device_path.to_owned();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(10)).await;
            let _ = exec::run("ledctl", &[format!("normal={dev}")], None, Duration::from_secs(5)).await;
        });
        return Ok("Enclosure locate LED activated for 10 seconds.".into());
    }

    // Fallback: harmless read-only pattern for 6 seconds so drive activity LED flashes.
    let dev = device_path.to_owned();
    tokio::task::spawn_blocking(move || {
        use std::{fs::File, io::Read};
        let Ok(mut f) = File::open(&dev) else { return };
        let mut buf = vec![0u8; 256 * 1024];
        for _ in 0..12 {
            let _ = f.read(&mut buf);
            std::thread::sleep(Duration::from_millis(400));
        }
    });
    Ok("Blinking disk activity light with read pattern for 6 seconds.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excludes_installer_usb_and_zfs_pools_from_candidates() {
        let json = r#"{"blockdevices":[
          {"name":"sda","path":"/dev/sda","size":4000787030016,"type":"disk","model":"WD Red Plus","serial":"WD-1","rota":true,"tran":"sata","rm":false,"id-link":"ata-WD_1",
            "children":[{"name":"sda1","path":"/dev/sda1","size":4000776716288,"type":"part","fstype":"zfs_member","label":"tank"}]},
          {"name":"nvme0n1","path":"/dev/nvme0n1","size":500107862016,"type":"disk","model":"Samsung 990 PRO","serial":"S6B2NJ0W412","rota":false,"tran":"nvme","rm":false,"id-link":"nvme-Samsung_990_S6B2NJ0W412"},
          {"name":"sdb","path":"/dev/sdb","size":32000000000,"type":"disk","model":"SanDisk Ultra","serial":"USB1","rota":false,"tran":"usb","rm":true,"id-link":"usb-SanDisk"}
        ]}"#;
        let parsed = parse_lsblk(json).unwrap();
        let inv = classify_inventory(parsed, Some("sdb"), Vec::new());

        let nvme = inv.disks.iter().find(|d| d.disk.name == "nvme0n1").unwrap();
        assert_eq!(nvme.role, "candidate");
        assert!(nvme.recommended);

        let pool = inv.disks.iter().find(|d| d.disk.name == "sda").unwrap();
        assert_eq!(pool.role, "protected_data");
        assert!(!pool.recommended);

        let usb = inv.disks.iter().find(|d| d.disk.name == "sdb").unwrap();
        assert_eq!(usb.role, "installer_media");
        assert!(!usb.recommended);
    }

    #[test]
    fn parses_zpool_import_output() {
        let sample = r#"
   pool: tank
     id: 1234567890
  state: ONLINE
 action: The pool can be imported using its name or numeric identifier.
 config:

        tank                    ONLINE
          raidz1-0              ONLINE
            ata-WDC_WD40_WX12   ONLINE
            ata-WDC_WD40_WX34   ONLINE
            ata-WDC_WD40_WX56   ONLINE
"#;
        let pools = parse_zpool_import(sample);
        assert_eq!(pools.len(), 1);
        assert_eq!(pools[0].name, "tank");
        assert_eq!(pools[0].state, "ONLINE");
        assert_eq!(pools[0].disks.len(), 3);
    }
}
