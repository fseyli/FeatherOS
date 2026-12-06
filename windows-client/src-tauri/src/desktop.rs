//! Windows desktop integration: Mica backdrop, "Start with Windows", and the
//! "Send with Feather" entry in Explorer's right-click menu. All registry
//! writes go to HKEY_CURRENT_USER, so no admin rights are needed and each
//! setting can be switched off again from the app.

use serde::Serialize;

/// Command-line flag Explorer passes with the selected file.
pub const SEND_FLAG: &str = "--send";
/// Flag used by the Run key so autostart opens straight to the tray.
pub const BACKGROUND_FLAG: &str = "--background";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopSettings {
    pub start_with_windows: bool,
    pub explorer_menu: bool,
    pub mica: bool,
}

/// File paths passed as `--send <path> [<path> …]`.
pub fn send_paths(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut take = false;
    for a in args.iter().skip(1) {
        if a == SEND_FLAG {
            take = true;
        } else if take && !a.starts_with("--") {
            out.push(a.clone());
        }
    }
    out
}

/// Mica needs Windows 11 (build 22000 or later).
pub fn supports_mica() -> bool {
    #[cfg(windows)]
    {
        windows_version::OsVersion::current().build >= 22000
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(windows)]
mod reg {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const RUN_VALUE: &str = "Feather";
    const MENU: &str = r"Software\Classes\*\shell\FeatherSend";

    fn exe() -> std::io::Result<String> {
        Ok(std::env::current_exe()?.display().to_string())
    }

    pub fn autostart_enabled() -> bool {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(RUN, KEY_READ)
            .and_then(|k| k.get_value::<String, _>(RUN_VALUE))
            .is_ok()
    }

    pub fn set_autostart(on: bool) -> std::io::Result<()> {
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN)?;
        if on {
            key.set_value(RUN_VALUE, &format!("\"{}\" {}", exe()?, super::BACKGROUND_FLAG))
        } else {
            match key.delete_value(RUN_VALUE) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                other => other,
            }
        }
    }

    pub fn menu_enabled() -> bool {
        RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(MENU, KEY_READ).is_ok()
    }

    pub fn set_menu(on: bool) -> std::io::Result<()> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if on {
            let exe = exe()?;
            let (key, _) = hkcu.create_subkey(MENU)?;
            key.set_value("MUIVerb", &"Send with Feather")?;
            key.set_value("Icon", &format!("\"{exe}\",0"))?;
            let (cmd, _) = key.create_subkey("command")?;
            cmd.set_value("", &format!("\"{exe}\" {} \"%1\"", super::SEND_FLAG))
        } else {
            match hkcu.delete_subkey_all(MENU) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                other => other,
            }
        }
    }

    #[allow(dead_code)]
    pub fn writable() -> bool {
        RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(r"Software\Classes", KEY_WRITE).is_ok()
    }
}

pub fn settings() -> DesktopSettings {
    #[cfg(windows)]
    {
        DesktopSettings { start_with_windows: reg::autostart_enabled(), explorer_menu: reg::menu_enabled(), mica: supports_mica() }
    }
    #[cfg(not(windows))]
    {
        DesktopSettings { start_with_windows: false, explorer_menu: false, mica: false }
    }
}

pub fn set_start_with_windows(on: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        reg::set_autostart(on).map_err(|e| format!("Couldn't change the startup setting: {e}"))
    }
    #[cfg(not(windows))]
    {
        let _ = on;
        Err("Only available on Windows".into())
    }
}

pub fn set_explorer_menu(on: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        reg::set_menu(on).map_err(|e| format!("Couldn't change the Explorer menu: {e}"))
    }
    #[cfg(not(windows))]
    {
        let _ = on;
        Err("Only available on Windows".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn send_paths_reads_everything_after_the_flag() {
        let args: Vec<String> = ["feather.exe", "--send", r"C:\a b\one.txt", r"C:\two.png"].iter().map(|s| s.to_string()).collect();
        assert_eq!(send_paths(&args), vec![r"C:\a b\one.txt".to_string(), r"C:\two.png".to_string()]);
    }

    #[test]
    fn send_paths_ignores_other_flags() {
        let args: Vec<String> = ["feather.exe", "--background"].iter().map(|s| s.to_string()).collect();
        assert!(send_paths(&args).is_empty());
    }
}
