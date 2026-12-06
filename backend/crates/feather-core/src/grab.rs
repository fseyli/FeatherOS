//! Grab-and-go drive: a USB drive that holds an encrypted copy of everything
//! irreplaceable, readable on any computer even if Feather is gone.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::{error::CoreError, exec};

/// Where the drive is mounted when Feather mounts it itself.
pub const MOUNT: &str = "/mnt/feather-grab-and-go";

pub fn valid_uuid(uuid: &str) -> bool {
    !uuid.is_empty() && uuid.len() <= 64 && uuid.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// The mount point of `device` (a /dev path), from /proc/mounts.
fn mounted_at(device: &Path) -> Option<String> {
    let real = std::fs::canonicalize(device).ok()?;
    let mounts = std::fs::read_to_string("/proc/mounts").ok()?;
    mounts.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        let dev = it.next()?;
        let at = it.next()?;
        (std::fs::canonicalize(dev).ok()? == real).then(|| at.replace("\\040", " "))
    })
}

pub const README: &str = "FEATHER GRAB-AND-GO DRIVE
=========================

This drive holds an encrypted copy of the files your Feather server marks as
irreplaceable: phone and PC backups, documents and personal photos.

The copy is a restic repository in the folder `feather-backup`. You need the
passphrase you chose when you set up this drive in Feather.

Restore with Feather
--------------------
Plug the drive into the Feather server, open Backup, pick \"Grab-and-go drive\"
and choose Restore.

Restore on any computer, without Feather
----------------------------------------
1. Get restic (free, open source): https://restic.net
   - A Linux copy is on this drive: restic-linux-amd64
   - Windows: download restic_*_windows_amd64.zip from
     https://github.com/restic/restic/releases
   - Mac: `brew install restic`
2. List the copies:
     restic -r <this drive>/feather-backup snapshots
3. Copy everything back into a folder:
     restic -r <this drive>/feather-backup restore latest --target ./restored
   Or browse it like a folder (Linux/Mac):
     restic -r <this drive>/feather-backup mount ./browse

Keep this drive somewhere other than next to the server (a drawer at work, a
relative's house), and plug it into the server about once a month so it
refreshes. Feather reminds you when it's been more than 30 days.
";

/// Mounts the drive (if it isn't already), writes the README and a Linux
/// restic, and returns where the drive is mounted.
pub async fn prepare(uuid: &str) -> Result<String, CoreError> {
    if !valid_uuid(uuid) {
        return Err(CoreError::bad("invalid drive id"));
    }
    let dev = PathBuf::from(format!("/dev/disk/by-uuid/{uuid}"));
    if !dev.exists() {
        return Err(CoreError::unavailable("The grab-and-go drive isn't plugged in"));
    }
    let at = match mounted_at(&dev) {
        Some(at) => at,
        None => {
            tokio::fs::create_dir_all(MOUNT).await?;
            let args = vec!["-o".to_string(), "noatime".to_string(), dev.display().to_string(), MOUNT.to_string()];
            let out = exec::run("mount", &args, None, Duration::from_secs(30)).await?;
            if !out.success() {
                return Err(CoreError::bad(format!("Couldn't mount the drive: {}", out.error_text())));
            }
            MOUNT.to_string()
        }
    };
    let root = Path::new(&at);
    tokio::fs::write(root.join("README - Feather grab-and-go.txt"), README).await?;
    if Path::new("/usr/bin/restic").exists() {
        let _ = tokio::fs::copy("/usr/bin/restic", root.join("restic-linux-amd64")).await;
    }
    Ok(at)
}

/// Flushes and unmounts the drive so it can be unplugged.
pub async fn eject(uuid: &str) -> Result<(), CoreError> {
    if !valid_uuid(uuid) {
        return Err(CoreError::bad("invalid drive id"));
    }
    let dev = PathBuf::from(format!("/dev/disk/by-uuid/{uuid}"));
    let Some(at) = mounted_at(&dev) else { return Ok(()) };
    let _ = exec::run("sync", &[], None, Duration::from_secs(120)).await;
    let out = exec::run("umount", &[at], None, Duration::from_secs(60)).await?;
    if !out.success() {
        return Err(CoreError::bad(format!("The drive is still busy: {}", out.error_text())));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::valid_uuid;

    #[test]
    fn uuid_check() {
        assert!(valid_uuid("1234-ABCD"));
        assert!(valid_uuid("3f1c2a9e-77b0-4c55-9d1e-2b0a9e5c1d77"));
        assert!(!valid_uuid("../../etc"));
        assert!(!valid_uuid(""));
    }
}
