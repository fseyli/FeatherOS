//! Samba and NFS shares: validation, rendering and applying.
//!
//! The agent renders the configuration itself from structured share
//! definitions, so the web service can never inject Samba directives such as
//! `root preexec` that would run commands as root.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    CoreError,
    exec,
    names::valid_unix_user,
    policy::SMB_CONF,
};

pub const SMB_INCLUDE: &str = "/etc/samba/feather-shares.conf";
pub const NFS_EXPORTS: &str = "/etc/exports.d/feather.exports";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ShareUser {
    pub user: String,
    pub write: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Share {
    #[serde(default)]
    pub id: i64,
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub comment: String,
    #[serde(default = "yes")]
    pub smb: bool,
    #[serde(default)]
    pub nfs: bool,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub guest: bool,
    #[serde(default)]
    pub smb_users: Vec<ShareUser>,
    #[serde(default)]
    pub nfs_clients: String,
    /// Set by the agent when the folder is on ZFS: Windows' "Previous
    /// Versions" tab then lists Feather's automatic snapshots.
    #[serde(default, skip_deserializing)]
    pub previous_versions: bool,
}

/// True when `path` lives on a ZFS dataset (an ancestor has `.zfs/snapshot`).
pub fn on_zfs(path: &Path) -> bool {
    path.ancestors().any(|p| p.join(".zfs").join("snapshot").is_dir())
}

fn yes() -> bool {
    true
}

pub fn valid_share_name(name: &str) -> bool {
    const RESERVED: [&str; 5] = ["global", "homes", "printers", "print$", "ipc$"];
    (1..=32).contains(&name.len())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-' | '.'))
        && !RESERVED.contains(&name.to_ascii_lowercase().as_str())
}

pub fn valid_nfs_client(client: &str) -> bool {
    !client.is_empty()
        && client.len() <= 100
        && client.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '/' | '*' | '-'))
}

/// Check a share that is about to be written. `root` is the only tree shares
/// may point into; the path must already be canonical.
pub fn check_share(share: &Share, root: &Path) -> Result<(), String> {
    if !valid_share_name(&share.name) {
        return Err(format!("invalid share name `{}`", share.name));
    }
    if share.comment.contains(['\n', '\r', '[', ']']) || share.comment.len() > 200 {
        return Err("the comment contains unsupported characters".into());
    }
    let path = Path::new(&share.path);
    if share.path.contains(['\n', '\r', '"', '\0']) || !path.is_absolute() {
        return Err("the folder path contains unsupported characters".into());
    }
    let canonical = std::fs::canonicalize(path).map_err(|_| format!("{} does not exist", share.path))?;
    if canonical != path || !canonical.starts_with(root) || !canonical.is_dir() {
        return Err(format!("shares must be folders inside {}", root.display()));
    }
    if let Some(u) = share.smb_users.iter().find(|u| !valid_unix_user(&u.user)) {
        return Err(format!("`{}` is not a valid user name", u.user));
    }
    if share.nfs {
        if let Some(bad) = share.nfs_clients.split_whitespace().find(|c| !valid_nfs_client(c)) {
            return Err(format!("`{bad}` is not a valid NFS client"));
        }
        if share.nfs_clients.trim().is_empty() {
            return Err("NFS shares need at least one client".into());
        }
    }
    Ok(())
}

pub fn render_smb(shares: &[Share]) -> String {
    let mut out = String::from("# Managed by Feather OS. Edit shares in the web interface; changes here are overwritten.\n");
    for s in shares.iter().filter(|s| s.smb) {
        out.push_str(&format!("\n[{}]\n", s.name));
        out.push_str(&format!("   path = {}\n", s.path));
        if !s.comment.is_empty() {
            out.push_str(&format!("   comment = {}\n", s.comment));
        }
        out.push_str("   browseable = yes\n");
        out.push_str(&format!("   read only = {}\n", if s.read_only { "yes" } else { "no" }));
        out.push_str(&format!("   guest ok = {}\n", if s.guest { "yes" } else { "no" }));
        if !s.guest && !s.smb_users.is_empty() {
            let users: Vec<&str> = s.smb_users.iter().map(|u| u.user.as_str()).collect();
            out.push_str(&format!("   valid users = {}\n", users.join(" ")));
            if !s.read_only {
                // On a writable share every valid user may write unless listed as read-only.
                let readers: Vec<&str> = s.smb_users.iter().filter(|u| !u.write).map(|u| u.user.as_str()).collect();
                if !readers.is_empty() {
                    out.push_str(&format!("   read list = {}\n", readers.join(" ")));
                }
                let writers: Vec<&str> = s.smb_users.iter().filter(|u| u.write).map(|u| u.user.as_str()).collect();
                if !writers.is_empty() {
                    out.push_str(&format!("   write list = {}\n", writers.join(" ")));
                }
            }
        }
        out.push_str("   create mask = 0664\n   directory mask = 0775\n");
        if s.previous_versions {
            // Feather's scheduled snapshots: feather-<hourly|daily|weekly|monthly>-YYYYMMDD-HHMMSS (UTC).
            out.push_str("   vfs objects = fruit streams_xattr shadow_copy2\n   fruit:metadata = stream\n");
            out.push_str("   shadow:snapdir = .zfs/snapshot\n   shadow:sort = desc\n   shadow:localtime = no\n");
            out.push_str("   shadow:snapprefix = ^feather-\\(hourly\\|daily\\|weekly\\|monthly\\)\n");
            out.push_str("   shadow:delimiter = -\n   shadow:format = %Y%m%d-%H%M%S\n");
        } else {
            out.push_str("   vfs objects = fruit streams_xattr\n   fruit:metadata = stream\n");
        }
    }
    out
}

pub fn render_nfs(shares: &[Share]) -> String {
    let mut out = String::from("# Managed by Feather OS. Edit shares in the web interface; changes here are overwritten.\n");
    for s in shares.iter().filter(|s| s.nfs) {
        let mode = if s.read_only { "ro" } else { "rw" };
        let clients: Vec<String> = s
            .nfs_clients
            .split_whitespace()
            .map(|c| format!("{c}({mode},sync,no_subtree_check,root_squash)"))
            .collect();
        out.push_str(&format!("\"{}\" {}\n", s.path, clients.join(" ")));
    }
    out
}

/// Write both configuration files and reload the services. Returns warnings
/// for services that are not installed.
pub async fn apply(shares: &[Share], root: &Path) -> Result<Vec<String>, CoreError> {
    let root: PathBuf = std::fs::canonicalize(root).map_err(|_| CoreError::unavailable(format!("{} does not exist", root.display())))?;
    for share in shares {
        check_share(share, &root).map_err(CoreError::bad)?;
    }
    let mut warnings = Vec::new();
    let short = std::time::Duration::from_secs(15);
    let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();

    if Path::new(SMB_CONF).exists() {
        let marked: Vec<Share> = shares
            .iter()
            .cloned()
            .map(|mut s| {
                s.previous_versions = on_zfs(Path::new(&s.path));
                s
            })
            .collect();
        tokio::fs::write(SMB_INCLUDE, render_smb(&marked)).await?;
        let conf = tokio::fs::read_to_string(SMB_CONF).await?;
        let include = format!("include = {SMB_INCLUDE}");
        if !conf.lines().any(|l| l.trim() == include) {
            tokio::fs::write(SMB_CONF, format!("{}\n# Added by Feather OS\n{include}\n", conf.trim_end())).await?;
        }
        let check = exec::run("testparm", &args(&["-s", SMB_CONF]), None, short).await?;
        if !check.success() {
            return Err(CoreError::bad(format!("Samba rejected the configuration: {}", check.error_text())));
        }
        if !exec::run("smbcontrol", &args(&["smbd", "reload-config"]), None, short).await.is_ok_and(|o| o.success()) {
            let _ = exec::run("systemctl", &args(&["reload-or-restart", "smbd"]), None, short).await;
        }
    } else if shares.iter().any(|s| s.smb) {
        warnings.push("Samba is not installed, so SMB shares are saved but not active (install samba).".into());
    }

    if Path::new("/etc/exports.d").is_dir() {
        tokio::fs::write(NFS_EXPORTS, render_nfs(shares)).await?;
        match exec::run("exportfs", &args(&["-ra"]), None, short).await {
            Ok(out) if !out.success() => {
                return Err(CoreError::bad(format!("NFS rejected the exports: {}", out.error_text())));
            }
            Ok(_) => {}
            Err(_) => warnings.push("exportfs is not available; NFS changes apply after nfs-kernel-server is installed.".into()),
        }
    } else if shares.iter().any(|s| s.nfs) {
        warnings.push("The NFS server is not installed, so NFS shares are saved but not active (install nfs-kernel-server).".into());
    }
    Ok(warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn share(path: &str) -> Share {
        Share {
            id: 1,
            name: "Media".into(),
            path: path.into(),
            comment: String::new(),
            smb: true,
            nfs: false,
            read_only: false,
            guest: false,
            smb_users: vec![ShareUser { user: "alex".into(), write: true }],
            nfs_clients: String::new(),
            previous_versions: false,
        }
    }

    #[test]
    fn injected_directives_are_refused() {
        let dir = std::env::temp_dir();
        let root = std::fs::canonicalize(&dir).unwrap();
        let mut s = share(root.to_str().unwrap());
        s.comment = "x\n   root preexec = /bin/sh".into();
        assert!(check_share(&s, &root).is_err());
        let mut s = share(root.to_str().unwrap());
        s.name = "x]\n[evil".into();
        assert!(check_share(&s, &root).is_err());
        let mut s = share(root.to_str().unwrap());
        s.smb_users[0].user = "a b".into();
        assert!(check_share(&s, &root).is_err());
    }

    #[test]
    fn paths_must_stay_inside_the_root() {
        let root = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        let inner = root.join("feather-share-test");
        std::fs::create_dir_all(&inner).unwrap();
        let inner = std::fs::canonicalize(&inner).unwrap();
        assert!(check_share(&share(inner.to_str().unwrap()), &root).is_ok());
        // Non-canonical spelling of the same folder is refused.
        let sneaky = format!("{}/../{}", inner.display(), inner.file_name().unwrap().to_str().unwrap());
        assert!(check_share(&share(&sneaky), &root).is_err());
        // Outside the root.
        assert!(check_share(&share(inner.to_str().unwrap()), &inner.join("nope")).is_err());
    }
}

#[cfg(test)]
mod previous_versions_tests {
    use super::*;

    #[test]
    fn zfs_shares_get_shadow_copies() {
        let mut s = Share {
            id: 1,
            name: "Photos".into(),
            path: "/DATA/Photos".into(),
            comment: String::new(),
            smb: true,
            nfs: false,
            read_only: false,
            guest: false,
            smb_users: vec![],
            nfs_clients: String::new(),
            previous_versions: false,
        };
        assert!(!render_smb(std::slice::from_ref(&s)).contains("shadow_copy2"));
        s.previous_versions = true;
        let text = render_smb(&[s]);
        assert!(text.contains("vfs objects = fruit streams_xattr shadow_copy2"));
        assert!(text.contains(r"shadow:snapprefix = ^feather-\(hourly\|daily\|weekly\|monthly\)"));
        assert!(text.contains("shadow:format = %Y%m%d-%H%M%S"));
    }
}
