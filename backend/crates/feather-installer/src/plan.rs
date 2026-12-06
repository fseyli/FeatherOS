//! `InstallPlan` — the single structured plan shared by the interactive wizard,
//! headless remote pairing, and unattended `feather-setup.toml` manifests.

use feather_core::{
    CoreError,
    names::{valid_device_path, valid_hostname, valid_iface, valid_pool_name, valid_unix_user},
    power::PowerProfileConfig,
};
use serde::{Deserialize, Serialize};

pub const ESP_BYTES: u64 = 512 * 1024 * 1024;
pub const SLOT_BYTES: u64 = 4 * 1024 * 1024 * 1024;
pub const RECOVERY_BYTES: u64 = 1536 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum InstallType {
    #[default]
    Recommended,
    Custom,
    Minimal,
    Unattended,
    Repair,
    ReinstallKeepData,
    FactoryReset,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocaleConfig {
    pub language: String,
    pub keyboard: String,
    pub region: String,
    pub timezone: String,
}

impl Default for LocaleConfig {
    fn default() -> Self {
        Self {
            language: "en_US.UTF-8".into(),
            keyboard: "us".into(),
            region: "US".into(),
            timezone: "UTC".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SystemDiskPlan {
    /// Persistent `/dev/disk/by-id/...` identifier (required before execution).
    pub by_id: String,
    /// Hardware serial number (re-checked right before writing).
    pub serial: String,
    /// Expected disk capacity in bytes (re-checked right before writing).
    pub expected_size_bytes: u64,
    pub model: Option<String>,
    pub encrypt_luks2: bool,
    pub enroll_tpm2: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PoolGoal {
    MostSpace,
    Balanced,
    Safest,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum DataStoragePlan {
    ImportPool {
        name: String,
        #[serde(default = "default_true")]
        read_only_initial: bool,
    },
    CreatePool {
        name: String,
        goal: PoolGoal,
        disk_by_ids: Vec<String>,
    },
    #[default]
    Defer,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkPlan {
    pub hostname: String,
    pub interface: Option<String>,
    /// "dhcp" or "static"
    pub mode: String,
    pub address_cidr: Option<String>,
    pub gateway: Option<String>,
    pub dns: Vec<String>,
}

impl Default for NetworkPlan {
    fn default() -> Self {
        Self {
            hostname: "feather".into(),
            interface: None,
            mode: "dhcp".into(),
            address_cidr: None,
            gateway: None,
            dns: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountPlan {
    pub display_name: String,
    pub username: String,
    /// Plaintext password kept in memory during install; omitted when exporting setup TOML.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    pub enable_passkey_oobe: bool,
    pub enable_totp_oobe: bool,
    pub enable_ssh: bool,
    #[serde(default)]
    pub ssh_authorized_keys: Vec<String>,
    /// Off by default per spec.
    pub telemetry_opt_in: bool,
    pub auto_security_updates: bool,
}

impl Default for AccountPlan {
    fn default() -> Self {
        Self {
            display_name: String::new(),
            username: String::new(),
            password: None,
            enable_passkey_oobe: true,
            enable_totp_oobe: true,
            enable_ssh: false,
            ssh_authorized_keys: Vec::new(),
            telemetry_opt_in: false,
            auto_security_updates: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallPlan {
    pub schema_version: u32,
    pub install_type: InstallType,
    pub locale: LocaleConfig,
    pub power: PowerProfileConfig,
    pub system_disk: SystemDiskPlan,
    pub profiles: Vec<String>,
    pub modules: Vec<String>,
    pub data_storage: DataStoragePlan,
    pub network: NetworkPlan,
    pub account: AccountPlan,
}

impl Default for InstallPlan {
    fn default() -> Self {
        Self {
            schema_version: 1,
            install_type: InstallType::Recommended,
            locale: LocaleConfig::default(),
            power: PowerProfileConfig::default(),
            system_disk: SystemDiskPlan::default(),
            profiles: vec!["file_server".into(), "self_hosted".into()],
            modules: vec!["core".into(), "shares".into(), "docker".into(), "zfs".into()],
            data_storage: DataStoragePlan::Defer,
            network: NetworkPlan::default(),
            account: AccountPlan::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartitionEntry {
    pub number: u8,
    pub label: String,
    pub fstype: String,
    pub mountpoint: String,
    pub size_bytes: u64,
    pub encrypted: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FootprintEstimate {
    pub idle_ram_mb: u64,
    pub disk_usage_mb: u64,
    pub suggested_apps: Vec<String>,
    pub is_estimate: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanValidation {
    pub valid: bool,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub partitions: Vec<PartitionEntry>,
    pub footprint: FootprintEstimate,
    pub serial_last4: String,
}

/// Offline check against the most common breached/weak passwords.
const COMMON_PASSWORDS: [&str; 24] = [
    "password", "password1", "password123", "12345678", "123456789", "1234567890",
    "qwerty123", "admin123", "adminadmin", "administrator", "root1234", "letmein123",
    "welcome1", "welcome123", "feather", "featheros", "feather123", "changeme",
    "changeme123", "iloveyou", "monkey123", "dragon123", "football", "server123",
];

pub fn check_password_strength(password: &str) -> Result<u8, String> {
    if password.len() < 10 {
        return Err("Password must be at least 10 characters.".into());
    }
    let lower = password.to_ascii_lowercase();
    if COMMON_PASSWORDS.iter().any(|bad| lower == *bad) {
        return Err("This password appears in common breach lists. Choose a unique passphrase.".into());
    }
    let has_lower = password.chars().any(|c| c.is_ascii_lowercase());
    let has_upper = password.chars().any(|c| c.is_ascii_uppercase());
    let has_digit = password.chars().any(|c| c.is_ascii_digit());
    let has_symbol = password.chars().any(|c| !c.is_ascii_alphanumeric());
    let classes = u8::from(has_lower) + u8::from(has_upper) + u8::from(has_digit) + u8::from(has_symbol);
    let score = if password.len() >= 16 && classes >= 3 {
        4
    } else if password.len() >= 12 && classes >= 2 {
        3
    } else if classes >= 2 {
        2
    } else {
        1
    };
    Ok(score)
}

impl InstallPlan {
    pub fn serial_last4(&self) -> String {
        let s = self.system_disk.serial.trim();
        let chars: Vec<char> = s.chars().collect();
        if chars.len() <= 4 {
            s.to_owned()
        } else {
            chars[chars.len() - 4..].iter().collect()
        }
    }

    pub fn partition_layout(&self) -> Vec<PartitionEntry> {
        let fixed = ESP_BYTES + SLOT_BYTES * 2 + RECOVERY_BYTES + 1024 * 1024;
        let state_bytes = self.system_disk.expected_size_bytes.saturating_sub(fixed);
        vec![
            PartitionEntry {
                number: 1,
                label: "FEATHER-ESP".into(),
                fstype: "vfat".into(),
                mountpoint: "/efi".into(),
                size_bytes: ESP_BYTES,
                encrypted: false,
            },
            PartitionEntry {
                number: 2,
                label: "feather-a".into(),
                fstype: "erofs".into(),
                mountpoint: "system-a (active)".into(),
                size_bytes: SLOT_BYTES,
                encrypted: false,
            },
            PartitionEntry {
                number: 3,
                label: "feather-b".into(),
                fstype: "erofs".into(),
                mountpoint: "system-b".into(),
                size_bytes: SLOT_BYTES,
                encrypted: false,
            },
            PartitionEntry {
                number: 4,
                label: "feather-recovery".into(),
                fstype: "erofs".into(),
                mountpoint: "recovery".into(),
                size_bytes: RECOVERY_BYTES,
                encrypted: false,
            },
            PartitionEntry {
                number: 5,
                label: "feather-state".into(),
                fstype: if self.system_disk.encrypt_luks2 { "luks2→ext4".into() } else { "ext4".into() },
                mountpoint: "/feather-state".into(),
                size_bytes: state_bytes,
                encrypted: self.system_disk.encrypt_luks2,
            },
            PartitionEntry { number: 6, label: "BIOS boot".into(), fstype: "BIOS".into(), mountpoint: String::new(), size_bytes: 1024*1024, encrypted: false },
        ]
    }

    pub fn footprint(&self) -> FootprintEstimate {
        let mut ram_mb: u64 = 220; // Feather core baseline estimate
        let mut disk_mb: u64 = 2400; // Base OS EROFS + recovery baseline
        for m in &self.modules {
            match m.as_str() {
                "shares" => { ram_mb += 40; disk_mb += 120; }
                "docker" => { ram_mb += 150; disk_mb += 650; }
                "zfs" => { ram_mb += 1024; disk_mb += 180; }
                "tailscale" => { ram_mb += 35; disk_mb += 80; }
                "kvm" => { ram_mb += 200; disk_mb += 450; }
                "gpu" => { ram_mb += 40; disk_mb += 320; }
                "kiosk" => { ram_mb += 180; disk_mb += 260; }
                _ => {}
            }
        }
        let mut apps = Vec::new();
        for p in &self.profiles {
            match p.as_str() {
                "media_server" => { apps.push("Jellyfin"); apps.push("Immich"); }
                "self_hosted" => { apps.push("Nextcloud"); apps.push("Vaultwarden"); }
                "file_server" => { apps.push("Syncthing"); }
                "smart_home" => { apps.push("Home Assistant"); }
                "developer" => { apps.push("Gitea"); }
                "backup_target" => { apps.push("Restic REST"); }
                _ => {}
            }
        }
        apps.sort_unstable();
        apps.dedup();
        FootprintEstimate {
            idle_ram_mb: ram_mb,
            disk_usage_mb: disk_mb,
            suggested_apps: apps.into_iter().map(str::to_owned).collect(),
            is_estimate: true,
        }
    }

    pub fn validate(&self) -> PlanValidation {
        let mut errors = Vec::new();
        let mut warnings = Vec::new();

        if self.schema_version != 1 {
            errors.push(format!("Unsupported plan schema version {}", self.schema_version));
        }
        if let Err(err) = self.power.validate() {
            errors.push(err.message);
        }

        // System disk checks
        if self.system_disk.by_id.is_empty() || !valid_device_path(&self.system_disk.by_id) {
            errors.push("Select a valid system disk (/dev/disk/by-id/...).".into());
        }
        if self.system_disk.serial.trim().is_empty() {
            errors.push("Selected system disk must have a hardware serial number.".into());
        }
        if self.system_disk.expected_size_bytes < crate::disks::MIN_SYSTEM_DISK_BYTES {
            errors.push("Selected system disk must be at least 16 GB.".into());
        }

        // Network checks
        if !valid_hostname(&self.network.hostname) {
            errors.push("Hostname must be 1–63 lowercase letters, digits or hyphens.".into());
        }
        if let Some(ref iface) = self.network.interface
            && !iface.is_empty()
            && !valid_iface(iface)
        {
            errors.push(format!("Invalid network interface `{iface}`."));
        }
        if self.network.mode == "static" {
            if self.network.address_cidr.as_deref().unwrap_or("").trim().is_empty() {
                errors.push("Static IP mode requires an IPv4 address with prefix (e.g. 192.168.1.42/24).".into());
            }
            if self.network.gateway.as_deref().unwrap_or("").trim().is_empty() {
                warnings.push("No gateway specified for static IP — internet updates will wait until configured.".into());
            }
        }

        // Data storage checks
        match &self.data_storage {
            DataStoragePlan::ImportPool { name, .. } => {
                if !valid_pool_name(name) {
                    errors.push(format!("Invalid ZFS pool name `{name}`."));
                }
            }
            DataStoragePlan::CreatePool { name, disk_by_ids, goal } => {
                if !valid_pool_name(name) {
                    errors.push(format!("Invalid ZFS pool name `{name}`."));
                }
                if disk_by_ids.is_empty() {
                    errors.push("Select at least one data disk to create a pool.".into());
                }
                if disk_by_ids.iter().any(|d| d == &self.system_disk.by_id) {
                    errors.push("The system disk cannot also be part of a data pool.".into());
                }
                if matches!(goal, PoolGoal::Balanced) && disk_by_ids.len() < 2 {
                    warnings.push("Balanced redundancy needs at least 2 data disks.".into());
                }
                if matches!(goal, PoolGoal::Safest) && disk_by_ids.len() < 3 {
                    warnings.push("Safest redundancy (2-disk tolerance) needs at least 3 data disks.".into());
                }
            }
            DataStoragePlan::Defer => {}
        }

        // Account checks
        if !valid_unix_user(&self.account.username)
            || matches!(self.account.username.as_str(), "root" | "feather" | "nobody" | "daemon")
        {
            errors.push("Administrator username must be lowercase letters/digits/underscore and not a reserved system name.".into());
        }
        match self.account.password.as_deref() {
            Some(pw) if !pw.is_empty() => {
                if let Err(reason) = check_password_strength(pw) {
                    errors.push(reason);
                }
            }
            _ => errors.push("Administrator password is required (no default passwords exist).".into()),
        }
        if self.account.enable_ssh && self.account.ssh_authorized_keys.is_empty() {
            warnings.push("SSH is enabled with no public key yet — SSH stays key-only until you add one.".into());
        }
        for key in &self.account.ssh_authorized_keys {
            if !(key.starts_with("ssh-ed25519 ") || key.starts_with("ssh-rsa ") || key.starts_with("ecdsa-sha2-")) {
                errors.push("SSH keys must start with ssh-ed25519, ssh-rsa, or ecdsa-sha2-.".into());
                break;
            }
        }

        PlanValidation {
            valid: errors.is_empty(),
            errors,
            warnings,
            partitions: self.partition_layout(),
            footprint: self.footprint(),
            serial_last4: self.serial_last4(),
        }
    }

    /// Export a reusable `feather-setup.toml` manifest with the plaintext password stripped.
    pub fn to_setup_toml(&self) -> Result<String, CoreError> {
        let mut sanitized = self.clone();
        sanitized.account.password = None;
        toml::to_string_pretty(&sanitized).map_err(|e| CoreError::internal(format!("render setup TOML: {e}")))
    }

    pub fn from_setup_toml(text: &str) -> Result<Self, CoreError> {
        toml::from_str(text).map_err(|e| CoreError::bad(format!("invalid feather-setup.toml: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_plan() -> InstallPlan {
        let mut p = InstallPlan {
            system_disk: SystemDiskPlan {
                by_id: "/dev/disk/by-id/nvme-Samsung_990_S6B2NJ0W412".into(),
                serial: "S6B2NJ0W412".into(),
                expected_size_bytes: 500_000_000_000,
                model: Some("Samsung 990 PRO".into()),
                encrypt_luks2: true,
                enroll_tpm2: true,
            },
            ..Default::default()
        };
        p.account.display_name = "Alex Morgan".into();
        p.account.username = "alex".into();
        p.account.password = Some("Correct-Horse-Battery-99!".into());
        p
    }

    #[test]
    fn validates_complete_plan_and_partitions() {
        let p = valid_plan();
        let v = p.validate();
        assert!(v.valid, "errors: {:?}", v.errors);
        assert_eq!(v.serial_last4, "W412");
        assert_eq!(v.partitions.len(), 6);
        assert_eq!(v.partitions[0].size_bytes, ESP_BYTES);
        assert_eq!(v.partitions[1].label, "feather-a");
        assert_eq!(v.partitions[4].fstype, "luks2→ext4");
    }

    #[test]
    fn rejects_breached_passwords_and_reserved_usernames() {
        let mut p = valid_plan();
        p.account.password = Some("password123".into());
        p.account.username = "root".into();
        let v = p.validate();
        assert!(!v.valid);
        assert!(v.errors.iter().any(|e| e.contains("breach")));
        assert!(v.errors.iter().any(|e| e.contains("reserved")));
    }

    #[test]
    fn setup_toml_strips_password_and_roundtrips() {
        let p = valid_plan();
        let toml_text = p.to_setup_toml().unwrap();
        assert!(!toml_text.contains("Correct-Horse"));
        let back = InstallPlan::from_setup_toml(&toml_text).unwrap();
        assert_eq!(back.system_disk.serial, "S6B2NJ0W412");
        assert!(back.account.password.is_none());
    }
}
