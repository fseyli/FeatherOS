//! Non-ZFS storage adapters (Btrfs, ext4, XFS, mergerfs+SnapRAID) and LUKS2 data pools (M7).
//!
//! All commands use strict argv validation and never interpolate strings into a shell.
//! LUKS2 passphrases are sent via stdin pipe only, never command-line arguments.

use std::{fs, path::Path, time::Duration};

use serde::{Deserialize, Serialize};

use crate::{
    CoreError, exec,
    names::{valid_device_path, valid_pool_name},
};

pub const DATA_MOUNT_ROOT: &str = "/DATA";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormatVolumeRequest {
    pub name: String,
    /// `"btrfs"`, `"ext4"`, `"xfs"`, or `"mergerfs"`
    pub adapter: String,
    pub devices: Vec<String>,
    /// Optional parity device for SnapRAID (used with `mergerfs`).
    pub parity_device: Option<String>,
}

/// Validate a volume/pool label and target devices before formatting or mounting.
pub fn validate_format_request(req: &FormatVolumeRequest) -> Result<String, CoreError> {
    if !valid_pool_name(&req.name) {
        return Err(CoreError::bad("volume name must be a valid lowercase identifier (max 63 chars)"));
    }
    if !matches!(req.adapter.as_str(), "btrfs" | "ext4" | "xfs" | "mergerfs") {
        return Err(CoreError::bad("adapter must be btrfs, ext4, xfs, or mergerfs"));
    }
    if req.devices.is_empty() {
        return Err(CoreError::bad("at least one device or branch path is required"));
    }
    if req.adapter == "mergerfs" {
        for branch in &req.devices {
            if !branch.starts_with('/') || branch.contains("..") || branch.contains(':') || branch.chars().any(char::is_control) {
                return Err(CoreError::bad(format!("invalid mergerfs branch path `{branch}`")));
            }
        }
        if let Some(p) = req.parity_device.as_deref().filter(|s| !s.is_empty())
            && (!p.starts_with('/') || p.contains("..") || p.chars().any(char::is_control))
        {
            return Err(CoreError::bad("invalid SnapRAID parity path"));
        }
    } else {
        if req.adapter != "btrfs" && req.devices.len() != 1 {
            return Err(CoreError::bad(format!("{} accepts exactly one device", req.adapter)));
        }
        for dev in &req.devices {
            if !valid_device_path(dev) {
                return Err(CoreError::bad(format!("invalid block device `{dev}`")));
            }
        }
    }
    Ok(format!("{DATA_MOUNT_ROOT}/{}", req.name))
}

/// Render a safe, injection-free `/etc/snapraid.conf` for mergerfs + SnapRAID arrays.
pub fn render_snapraid_conf(parity_path: &str, data_branches: &[String]) -> Result<String, CoreError> {
    if !parity_path.starts_with('/') || parity_path.contains("..") || parity_path.chars().any(char::is_control) {
        return Err(CoreError::bad("invalid parity path"));
    }
    if data_branches.is_empty() {
        return Err(CoreError::bad("at least one data branch is required for SnapRAID"));
    }
    let mut out = String::from("# Managed by Feather OS\n");
    out.push_str(&format!("parity {parity_path}\n"));
    for (idx, branch) in data_branches.iter().enumerate() {
        if !branch.starts_with('/') || branch.contains("..") || branch.chars().any(char::is_control) {
            return Err(CoreError::bad(format!("invalid SnapRAID data branch `{branch}`")));
        }
        out.push_str(&format!("content {branch}/.snapraid.content\n"));
        out.push_str(&format!("data d{} {branch}/\n", idx + 1));
    }
    out.push_str("exclude *.unrecoverable\nexclude /tmp/\nexclude /lost+found/\nexclude .feather-trash/\n");
    Ok(out)
}

/// Format and mount a non-ZFS storage adapter volume on Linux.
pub async fn format_and_mount(req: &FormatVolumeRequest) -> Result<String, CoreError> {
    let mount_point = validate_format_request(req)?;
    if cfg!(not(target_os = "linux")) {
        return Err(CoreError::unavailable(format!(
            "formatting/mounting `{}` volumes requires a Linux host",
            req.adapter
        )));
    }

    fs::create_dir_all(&mount_point).map_err(|e| CoreError::internal(format!("mkdir {mount_point}: {e}")))?;

    match req.adapter.as_str() {
        "btrfs" => {
            let mut args = vec!["-f".into(), "-L".into(), req.name.clone()];
            args.extend(req.devices.iter().cloned());
            let out = exec::run("mkfs.btrfs", &args, None, Duration::from_secs(120)).await?;
            if !out.success() {
                return Err(CoreError::internal(format!("mkfs.btrfs failed: {}", out.error_text())));
            }
            let mount = exec::run("mount", &[req.devices[0].clone(), mount_point.clone()], None, Duration::from_secs(30)).await?;
            if !mount.success() {
                return Err(CoreError::internal(format!("mount failed: {}", mount.error_text())));
            }
        }
        "ext4" => {
            let out = exec::run("mkfs.ext4", &["-F".into(), "-L".into(), req.name.clone(), req.devices[0].clone()], None, Duration::from_secs(180)).await?;
            if !out.success() {
                return Err(CoreError::internal(format!("mkfs.ext4 failed: {}", out.error_text())));
            }
            let mount = exec::run("mount", &[req.devices[0].clone(), mount_point.clone()], None, Duration::from_secs(30)).await?;
            if !mount.success() {
                return Err(CoreError::internal(format!("mount failed: {}", mount.error_text())));
            }
        }
        "xfs" => {
            let out = exec::run("mkfs.xfs", &["-f".into(), "-L".into(), req.name.clone(), req.devices[0].clone()], None, Duration::from_secs(180)).await?;
            if !out.success() {
                return Err(CoreError::internal(format!("mkfs.xfs failed: {}", out.error_text())));
            }
            let mount = exec::run("mount", &[req.devices[0].clone(), mount_point.clone()], None, Duration::from_secs(30)).await?;
            if !mount.success() {
                return Err(CoreError::internal(format!("mount failed: {}", mount.error_text())));
            }
        }
        "mergerfs" => {
            if let Some(parity) = req.parity_device.as_deref().filter(|s| !s.is_empty()) {
                let conf = render_snapraid_conf(parity, &req.devices)?;
                fs::write("/etc/snapraid.conf", conf).map_err(|e| CoreError::internal(format!("write /etc/snapraid.conf: {e}")))?;
            }
            let branches = req.devices.join(":");
            let out = exec::run(
                "mergerfs",
                &["-o".into(), "defaults,allow_other,use_ino,category.create=mfs".into(), branches, mount_point.clone()],
                None,
                Duration::from_secs(30),
            )
            .await?;
            if !out.success() {
                return Err(CoreError::internal(format!("mergerfs failed: {}", out.error_text())));
            }
        }
        _ => return Err(CoreError::bad("unsupported storage adapter")),
    }
    Ok(mount_point)
}

/// Format a LUKS2 encrypted data device (passphrase delivered on stdin, never argv).
pub async fn luks_data_format(name: &str, device: &str, passphrase: &str) -> Result<String, CoreError> {
    if !valid_pool_name(name) {
        return Err(CoreError::bad("LUKS mapping name must be a valid lowercase identifier"));
    }
    if !valid_device_path(device) {
        return Err(CoreError::bad("invalid block device path"));
    }
    if passphrase.len() < 10 {
        return Err(CoreError::bad("LUKS2 passphrase must be at least 10 characters"));
    }
    if cfg!(not(target_os = "linux")) {
        return Err(CoreError::unavailable("LUKS2 data volume creation requires Linux with `cryptsetup`"));
    }
    let out = exec::run(
        "cryptsetup",
        &[
            "luksFormat".into(),
            "--type".into(),
            "luks2".into(),
            "--batch-mode".into(),
            "--key-file".into(),
            "-".into(),
            device.into(),
        ],
        Some(passphrase),
        Duration::from_secs(60),
    )
    .await?;
    if !out.success() {
        return Err(CoreError::internal(format!("cryptsetup luksFormat failed: {}", out.error_text())));
    }
    luks_data_unlock(name, device, passphrase).await
}

pub async fn luks_data_unlock(name: &str, device: &str, passphrase: &str) -> Result<String, CoreError> {
    if !valid_pool_name(name) || !valid_device_path(device) {
        return Err(CoreError::bad("invalid LUKS mapping name or device"));
    }
    if cfg!(not(target_os = "linux")) {
        return Err(CoreError::unavailable("LUKS2 unlock requires Linux with `cryptsetup`"));
    }
    let mapper = format!("feather-data-{name}");
    let out = exec::run(
        "cryptsetup",
        &["luksOpen".into(), "--key-file".into(), "-".into(), device.into(), mapper.clone()],
        Some(passphrase),
        Duration::from_secs(30),
    )
    .await?;
    if !out.success() {
        return Err(CoreError::bad(format!("cryptsetup luksOpen failed: {}", out.error_text())));
    }
    Ok(format!("/dev/mapper/{mapper}"))
}

pub async fn luks_data_lock(name: &str) -> Result<(), CoreError> {
    if !valid_pool_name(name) {
        return Err(CoreError::bad("invalid LUKS mapping name"));
    }
    if cfg!(not(target_os = "linux")) {
        return Err(CoreError::unavailable("LUKS2 lock requires Linux with `cryptsetup`"));
    }
    let mount_point = format!("{DATA_MOUNT_ROOT}/{name}");
    if Path::new(&mount_point).exists() {
        let _ = exec::run("umount", &[mount_point], None, Duration::from_secs(15)).await;
    }
    let mapper = format!("feather-data-{name}");
    let out = exec::run("cryptsetup", &["luksClose".into(), mapper], None, Duration::from_secs(30)).await?;
    if !out.success() {
        return Err(CoreError::bad(format!("cryptsetup luksClose failed: {}", out.error_text())));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_adapters_and_refuses_bad_devices() {
        let ok = FormatVolumeRequest {
            name: "media_xfs".into(),
            adapter: "xfs".into(),
            devices: vec!["/dev/sdb".into()],
            parity_device: None,
        };
        assert_eq!(validate_format_request(&ok).unwrap(), "/DATA/media_xfs");

        let multi_ext4 = FormatVolumeRequest {
            name: "bad".into(),
            adapter: "ext4".into(),
            devices: vec!["/dev/sdb".into(), "/dev/sdc".into()],
            parity_device: None,
        };
        assert!(validate_format_request(&multi_ext4).is_err());

        let bad_dev = FormatVolumeRequest {
            name: "bad".into(),
            adapter: "btrfs".into(),
            devices: vec!["/etc/passwd".into()],
            parity_device: None,
        };
        assert!(validate_format_request(&bad_dev).is_err());
    }

    #[test]
    fn renders_snapraid_conf_and_rejects_injection() {
        let conf = render_snapraid_conf("/mnt/parity/snapraid.parity", &["/mnt/d1".into(), "/mnt/d2".into()]).unwrap();
        assert!(conf.contains("parity /mnt/parity/snapraid.parity"));
        assert!(conf.contains("data d1 /mnt/d1/"));
        assert!(conf.contains("data d2 /mnt/d2/"));
        assert!(render_snapraid_conf("/mnt/p\nevil", &["/mnt/d1".into()]).is_err());
        assert!(render_snapraid_conf("/mnt/p", &["/mnt/../etc".into()]).is_err());
    }
}
