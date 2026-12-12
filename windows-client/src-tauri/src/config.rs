use std::path::PathBuf;

use anyhow::Context;
use serde::{Deserialize, Serialize};

const KEYRING_SERVICE: &str = "dev.featheros.client";
const KEYRING_TOKEN_USER: &str = "device_bearer_token";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchFolder {
    pub id: String,
    pub local_path: String,
    pub target_folder: String,
    pub enabled: bool,
    pub last_sync_at: Option<i64>,
    pub files_synced: u64,
    #[serde(default)]
    pub last_attempt_at: Option<i64>,
    #[serde(default)]
    pub last_success_at: Option<i64>,
    #[serde(default)]
    pub last_result: Option<crate::backup_watcher::FolderSyncReport>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmbSettings {
    pub drive_letter: String,
    pub share_name: String,
    pub username: String,
}

impl Default for SmbSettings {
    fn default() -> Self {
        Self {
            drive_letter: "Z".into(),
            share_name: "Media".into(),
            username: "feather".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickActionConfig {
    /// `"terminal"`, `"files"`, `"wol"`, or `"secondary_smb"`
    pub kind: String,
    pub label: String,
    pub wol_mac: Option<String>,
    pub secondary_share: Option<String>,
    pub secondary_drive: Option<String>,
}

impl Default for QuickActionConfig {
    fn default() -> Self {
        Self {
            kind: "terminal".into(),
            label: "Web Terminal".into(),
            wol_mac: None,
            secondary_share: Some("AppData".into()),
            secondary_drive: Some("Y".into()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientConfig {
    pub server_name: String,
    pub lan_url: Option<String>,
    pub vpn_url: Option<String>,
    pub device_id: String,
    pub device_name: String,
    pub token_prefix: Option<String>,
    pub smb: SmbSettings,
    pub watch_folders: Vec<WatchFolder>,
    pub quick_action: QuickActionConfig,
    pub autostart: bool,
    /// "Remember me": keep this PC signed in and remember the server and
    /// username. Off: Feather signs this PC out when it quits.
    #[serde(default = "remember_default")]
    pub remember: bool,
}

fn remember_default() -> bool {
    true
}

impl Default for ClientConfig {
    fn default() -> Self {
        let host = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows-PC".into());
        let safe_id: String = host
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .take(32)
            .collect();
        Self {
            server_name: "Feather OS".into(),
            lan_url: None,
            vpn_url: None,
            device_id: if safe_id.is_empty() { "windows-pc".into() } else { safe_id },
            device_name: host,
            token_prefix: None,
            smb: SmbSettings::default(),
            watch_folders: Vec::new(),
            quick_action: QuickActionConfig::default(),
            autostart: false,
            remember: true,
        }
    }
}

pub fn config_path() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("FeatherClient").join("config.json")
}

pub fn load_config() -> ClientConfig {
    let path = config_path();
    match std::fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => ClientConfig::default(),
    }
}

pub fn save_config(cfg: &ClientConfig) -> anyhow::Result<()> {
    let path = config_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).context("create config directory")?;
    }
    let json = serde_json::to_string_pretty(cfg)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

/// Store the scoped `fth_...` Bearer token securely in Windows Credential Manager.
pub fn store_device_token(token: &str) -> anyhow::Result<()> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_TOKEN_USER)?;
    entry.set_password(token)?;
    Ok(())
}

/// Retrieve the scoped `fth_...` Bearer token from Windows Credential Manager.
pub fn load_device_token() -> Option<String> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_TOKEN_USER).ok()?;
    entry.get_password().ok().filter(|t| !t.trim().is_empty())
}

/// Delete the stored device token from Windows Credential Manager.
pub fn clear_device_token() {
    if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, KEYRING_TOKEN_USER) {
        let _ = entry.delete_credential();
    }
}
