use std::process::Command;

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmbMountResult {
    pub mounted: bool,
    pub drive_letter: String,
    pub unc_path: String,
    pub message: String,
}

/// Strictly validate drive letter (`D`–`Z`) to prevent shell/arg injection.
pub fn normalize_drive_letter(raw: &str) -> anyhow::Result<char> {
    let trimmed = raw.trim().trim_end_matches(':').trim_end_matches('\\');
    let mut chars = trimmed.chars();
    let Some(ch) = chars.next() else {
        bail!("drive letter cannot be empty");
    };
    if chars.next().is_some() || !ch.is_ascii_alphabetic() {
        bail!("drive letter must be a single letter (e.g. Z)");
    }
    let upper = ch.to_ascii_uppercase();
    if matches!(upper, 'A' | 'B' | 'C') {
        bail!("system drive letter {upper}: is reserved");
    }
    Ok(upper)
}

/// Strictly validate host/IP and share name for UNC paths `\\<host>\<share>`.
pub fn build_unc_path(host: &str, share: &str) -> anyhow::Result<String> {
    let h = host.trim();
    let s = share.trim().trim_matches('\\').trim_matches('/');
    if h.is_empty()
        || !h
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        bail!("invalid server host for SMB mount");
    }
    if s.is_empty()
        || s.len() > 64
        || !s
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '))
    {
        bail!("invalid SMB share name");
    }
    Ok(format!(r"\\{h}\{s}"))
}

/// Store credentials via Windows `cmdkey`, map the SMB share via `net use`, and open in File Explorer.
pub fn mount_and_open(
    host: &str,
    drive_raw: &str,
    share_raw: &str,
    username: Option<&str>,
    password: Option<&str>,
) -> anyhow::Result<SmbMountResult> {
    let drive = normalize_drive_letter(drive_raw)?;
    let unc = build_unc_path(host, share_raw)?;
    let drive_colon = format!("{drive}:");

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;

        if let (Some(user), Some(pass)) = (username.filter(|u| !u.trim().is_empty()), password.filter(|p| !p.is_empty())) {
            let _ = Command::new("cmdkey")
                .creation_flags(CREATE_NO_WINDOW)
                .arg(format!("/add:{host}"))
                .arg(format!("/user:{}", user.trim()))
                .arg(format!("/pass:{pass}"))
                .output();
        }

        // Check if drive is already mapped; if not, invoke `net use`
        let root_path = format!(r"{drive}:\");
        if !std::path::Path::new(&root_path).exists() {
            let mut cmd = Command::new("net");
            cmd.creation_flags(CREATE_NO_WINDOW)
                .arg("use")
                .arg(&drive_colon)
                .arg(&unc)
                .arg("/persistent:yes");
            if let Some(user) = username.filter(|u| !u.trim().is_empty()) {
                cmd.arg(format!("/user:{}", user.trim()));
                if let Some(pass) = password.filter(|p| !p.is_empty()) {
                    cmd.arg(pass);
                }
            }
            let out = cmd.output().context("failed to execute `net use`")?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr);
                let stdout = String::from_utf8_lossy(&out.stdout);
                let detail = if !stderr.trim().is_empty() {
                    stderr.trim().to_owned()
                } else {
                    stdout.trim().to_owned()
                };
                bail!("SMB mount failed: {detail}");
            }
        }

        Command::new("explorer.exe")
            .arg(&root_path)
            .spawn()
            .context("failed to open File Explorer")?;

        Ok(SmbMountResult {
            mounted: true,
            drive_letter: drive_colon,
            unc_path: unc,
            message: format!("Opened {drive}:\\ in File Explorer"),
        })
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (username, password, drive_colon);
        bail!("Native SMB `net use` mounting is only supported on Windows (target: {unc})")
    }
}

/// Disconnect an active Windows mapped drive (`net use <drive>: /delete /yes`).
pub fn unmount_drive(drive_raw: &str) -> anyhow::Result<String> {
    let drive = normalize_drive_letter(drive_raw)?;
    let drive_colon = format!("{drive}:");

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;

        let out = Command::new("net")
            .creation_flags(CREATE_NO_WINDOW)
            .args(["use", &drive_colon, "/delete", "/yes"])
            .output()
            .context("failed to execute `net use /delete`")?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            bail!("Could not disconnect {drive_colon}: {}", stderr.trim());
        }
        Ok(format!("Disconnected {drive_colon}"))
    }

    #[cfg(not(target_os = "windows"))]
    {
        bail!("Drive unmount is only supported on Windows ({drive_colon})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_drive_letters_and_unc_paths() {
        assert_eq!(normalize_drive_letter("z:").unwrap(), 'Z');
        assert_eq!(normalize_drive_letter("Y").unwrap(), 'Y');
        assert!(normalize_drive_letter("C").is_err());
        assert!(normalize_drive_letter("Z; calc").is_err());

        assert_eq!(build_unc_path("192.168.1.40", "Media").unwrap(), r"\\192.168.1.40\Media");
        assert!(build_unc_path("192.168.1.40 & whoami", "Media").is_err());
        assert!(build_unc_path("192.168.1.40", "../etc").is_err());
    }
}
