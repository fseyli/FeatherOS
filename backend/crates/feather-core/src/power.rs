//! Power & device profile detection, validation, and system configuration
//! rendering (plan §2.5a).
//!
//! Shared between `feather-installer` (Step 4: Power & device) and
//! `feather-agent` (Settings › Power). Never claims a firmware or hardware
//! capability is active unless it was actually read back from the system.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{CoreError, names::valid_iface};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Laptop,
    MiniPc,
    Desktop,
    Server,
    Vm,
    Unknown,
}

impl DeviceKind {
    /// Classify from the SMBIOS DMI `chassis_type` integer plus lid/battery hints.
    pub fn classify(chassis_type: Option<u16>, has_lid: bool, has_battery: bool, is_vm: bool) -> Self {
        if is_vm {
            return Self::Vm;
        }
        // SMBIOS specification chassis types:
        // 8 Portable, 9 Laptop, 10 Notebook, 11 Hand Held, 14 Sub Notebook, 31 Convertible, 32 Detachable
        match chassis_type {
            Some(8 | 9 | 10 | 11 | 14 | 31 | 32) => Self::Laptop,
            // 17 Main Server Chassis, 23 Rack Mount, 25 Multi-system, 28 Blade, 29 Blade Enclosure
            Some(17 | 23 | 25 | 28 | 29) => Self::Server,
            // 35 Mini PC, 36 Stick PC, 16 Lunch Box, 15 Space-saving
            Some(15 | 16 | 35 | 36) => Self::MiniPc,
            // 3 Desktop, 4 Low Profile Desktop, 6 Mini Tower, 7 Tower, 13 All in One
            Some(3 | 4 | 6 | 7 | 13) if !has_lid && !has_battery => Self::Desktop,
            _ if has_lid || has_battery => Self::Laptop,
            Some(3 | 4 | 6 | 7 | 13) => Self::Desktop,
            _ => Self::Unknown,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Laptop => "Laptop",
            Self::MiniPc => "Mini PC",
            Self::Desktop => "Desktop",
            Self::Server => "Server",
            Self::Vm => "Virtual machine",
            Self::Unknown => "Computer",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum PerformanceProfile {
    Quiet,
    #[default]
    Balanced,
    Fast,
}

/// Firmware "Restore on AC power loss" status.
/// Feather never claims it is enabled unless read back from the firmware interface.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AutoPowerOnCapability {
    Supported {
        enabled: bool,
        backend: String,
        attribute_path: String,
        current_value: String,
        enable_value: String,
    },
    ManualBios {
        vendor_hint: Option<String>,
        steps: Vec<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WolInterface {
    pub name: String,
    pub supported: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PowerCapabilities {
    pub platform: String,
    pub device_kind: DeviceKind,
    pub device_label: String,
    pub vendor: Option<String>,
    pub product_name: Option<String>,
    pub has_lid_switch: bool,
    pub lid_state: Option<String>,
    pub has_battery: bool,
    pub battery_name: Option<String>,
    pub battery_percent: Option<u8>,
    pub battery_status: Option<String>,
    pub ac_online: Option<bool>,
    pub charge_limit_supported: bool,
    pub charge_limit_current: Option<u8>,
    pub charge_limit_path: Option<String>,
    pub auto_power_on: AutoPowerOnCapability,
    pub has_watchdog: bool,
    pub watchdog_device: Option<String>,
    pub wol_interfaces: Vec<WolInterface>,
    pub external_ups: Option<String>,
    pub performance_profiles: Vec<PerformanceProfile>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PowerSchedule {
    pub enabled: bool,
    /// `HH:MM` 24-hour local time to shut down cleanly.
    pub shutdown_time: String,
    /// `HH:MM` 24-hour local time to wake via RTC (`rtcwake`).
    pub wake_time: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PowerProfileConfig {
    pub lid_closed_keep_running: bool,
    pub never_sleep: bool,
    /// Console/kiosk idle blanking in seconds (0 disables blanking).
    pub screen_blank_secs: u32,
    pub performance_profile: PerformanceProfile,
    /// Attempt to enable firmware AC-restore where supported.
    pub auto_power_on: bool,
    pub battery_as_ups: bool,
    /// Clean shutdown battery threshold (5..=50%).
    pub battery_shutdown_percent: u8,
    /// Optional battery charge end threshold (60, 80, or 100%).
    pub battery_charge_limit: Option<u8>,
    pub watchdog_enabled: bool,
    pub wol_interfaces: Vec<String>,
    /// Optional HDD spin-down idle time in minutes (never applied to system disk).
    pub disk_spindown_minutes: Option<u16>,
    pub schedule: Option<PowerSchedule>,
}

impl Default for PowerProfileConfig {
    fn default() -> Self {
        Self {
            lid_closed_keep_running: true,
            never_sleep: true,
            screen_blank_secs: 60,
            performance_profile: PerformanceProfile::Balanced,
            auto_power_on: false,
            battery_as_ups: true,
            battery_shutdown_percent: 15,
            battery_charge_limit: Some(80),
            watchdog_enabled: true,
            wol_interfaces: Vec::new(),
            disk_spindown_minutes: None,
            schedule: None,
        }
    }
}

impl PowerProfileConfig {
    /// Recommend safe defaults tailored to detected hardware.
    pub fn recommended_for(cap: &PowerCapabilities) -> Self {
        Self {
            lid_closed_keep_running: cap.has_lid_switch,
            battery_as_ups: cap.has_battery,
            battery_charge_limit: if cap.charge_limit_supported { Some(80) } else { None },
            watchdog_enabled: cap.has_watchdog,
            auto_power_on: matches!(cap.auto_power_on, AutoPowerOnCapability::Supported { enabled: true, .. }),
            wol_interfaces: cap.wol_interfaces.iter().filter(|w| w.supported).map(|w| w.name.clone()).collect(),
            ..Self::default()
        }
    }

    pub fn validate(&self) -> Result<(), CoreError> {
        if self.screen_blank_secs > 86_400 {
            return Err(CoreError::bad("screen blanking timeout must be 24 hours or less"));
        }
        if !(5..=50).contains(&self.battery_shutdown_percent) {
            return Err(CoreError::bad("battery shutdown threshold must be between 5% and 50%"));
        }
        if let Some(limit) = self.battery_charge_limit
            && !matches!(limit, 60 | 80 | 100)
        {
            return Err(CoreError::bad("battery charge limit must be 60, 80 or 100"));
        }
        for iface in &self.wol_interfaces {
            if !valid_iface(iface) {
                return Err(CoreError::bad(format!("invalid Wake-on-LAN interface name: {iface}")));
            }
        }
        if let Some(mins) = self.disk_spindown_minutes
            && !(5..=240).contains(&mins)
        {
            return Err(CoreError::bad("disk spin-down timer must be between 5 and 240 minutes"));
        }
        if let Some(sched) = &self.schedule
            && sched.enabled
        {
            validate_hhmm(&sched.shutdown_time)?;
            validate_hhmm(&sched.wake_time)?;
            if sched.shutdown_time == sched.wake_time {
                return Err(CoreError::bad("scheduled shutdown and wake times cannot be identical"));
            }
        }
        Ok(())
    }
}

fn validate_hhmm(s: &str) -> Result<(), CoreError> {
    let Some((h, m)) = s.split_once(':') else {
        return Err(CoreError::bad(format!("invalid time `{s}` (expected HH:MM)")));
    };
    let h: u8 = h.parse().map_err(|_| CoreError::bad(format!("invalid hour in `{s}`")))?;
    let m: u8 = m.parse().map_err(|_| CoreError::bad(format!("invalid minute in `{s}`")))?;
    if h > 23 || m > 59 {
        return Err(CoreError::bad(format!("time out of range: `{s}`")));
    }
    Ok(())
}

/// Render `/etc/systemd/logind.conf.d/feather-power.conf`.
pub fn render_logind_dropin(cfg: &PowerProfileConfig) -> String {
    let lid = if cfg.lid_closed_keep_running { "ignore" } else { "suspend" };
    let suspend_key = if cfg.never_sleep { "ignore" } else { "suspend" };
    let idle = if cfg.never_sleep { "ignore" } else { "suspend" };
    format!(
        "# Managed by Feather OS — Power & device profile\n\
         [Login]\n\
         HandleLidSwitch={lid}\n\
         HandleLidSwitchExternalPower={lid}\n\
         HandleLidSwitchDocked={lid}\n\
         HandleSuspendKey={suspend_key}\n\
         HandleHibernateKey={suspend_key}\n\
         HandlePowerKey=ignore\n\
         HandlePowerKeyLongPress=poweroff\n\
         IdleAction={idle}\n"
    )
}

/// Render `/etc/systemd/system.conf.d/feather-watchdog.conf` when hardware watchdog is enabled.
pub fn render_watchdog_dropin(cfg: &PowerProfileConfig) -> Option<String> {
    if !cfg.watchdog_enabled {
        return None;
    }
    Some(
        "# Managed by Feather OS — hardware freeze recovery\n\
         [Manager]\n\
         RuntimeWatchdogSec=60s\n\
         RebootWatchdogSec=10min\n"
            .into(),
    )
}

/// Render `/etc/sysctl.d/90-feather-power.conf` for automatic reboot on kernel panic.
pub fn render_sysctl_panic() -> String {
    "# Managed by Feather OS — automatic recovery after kernel panic\n\
     kernel.panic = 10\n\
     kernel.panic_on_oops = 1\n"
        .into()
}

/// Render `/etc/systemd/network/20-feather-wol-<iface>.link`.
pub fn render_wol_link(iface: &str) -> Result<String, CoreError> {
    if !valid_iface(iface) {
        return Err(CoreError::bad(format!("invalid interface name: {iface}")));
    }
    Ok(format!(
        "# Managed by Feather OS — Wake-on-LAN\n\
         [Match]\n\
         OriginalName={iface}\n\n\
         [Link]\n\
         WakeOnLan=magic\n"
    ))
}

/// Render `/etc/udev/rules.d/90-feather-battery-limit.rules` when a charge threshold is set.
pub fn render_battery_limit_udev(limit: u8) -> Result<String, CoreError> {
    if !matches!(limit, 60 | 80 | 100) {
        return Err(CoreError::bad("battery charge limit must be 60, 80 or 100"));
    }
    Ok(format!(
        "# Managed by Feather OS — battery longevity limit\n\
         SUBSYSTEM==\"power_supply\", ATTR{{type}}==\"Battery\", TEST==\"charge_control_end_threshold\", ATTR{{charge_control_end_threshold}}:=\"{limit}\"\n"
    ))
}

/// Recommended BIOS instructions when firmware-attributes cannot toggle AC power loss restore.
pub fn bios_steps_for_vendor(vendor: Option<&str>) -> Vec<String> {
    let lower = vendor.unwrap_or_default().to_ascii_lowercase();
    if lower.contains("lenovo") {
        vec![
            "Restart and press F1 (or Enter then F1) to open ThinkPad / Lenovo Setup.".into(),
            "Go to Config → Power → Power On with AC Attach and set it to Enabled.".into(),
            "Press F10 to save and exit.".into(),
        ]
    } else if lower.contains("dell") {
        vec![
            "Restart and press F2 to enter Dell BIOS Setup.".into(),
            "Go to Power Management → AC Recovery (or AC Behavior) → select Power On.".into(),
            "Apply changes and exit.".into(),
        ]
    } else if lower.contains("hp") || lower.contains("hewlett") {
        vec![
            "Restart and press F10 to open HP Computer Setup.".into(),
            "Go to Advanced → Power Management Options → After Power Loss → select Power On.".into(),
            "Save changes and exit.".into(),
        ]
    } else if lower.contains("asus") || lower.contains("asustek") {
        vec![
            "Restart and press Del or F2 to open UEFI BIOS Utility (Advanced Mode).".into(),
            "Go to Advanced → APM Configuration → Restore AC Power Loss → Power On.".into(),
            "Press F10 to save and exit.".into(),
        ]
    } else {
        vec![
            "Restart and enter your PC's BIOS / UEFI setup (usually Del, F2 or F10).".into(),
            "Find Power Management → 'Restore on AC Power Loss' or 'After Power Loss'.".into(),
            "Set it to 'Power On' (or 'Always On'), save and exit.".into(),
        ]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PowerApplyReport {
    pub applied_files: Vec<String>,
    pub warnings: Vec<String>,
    pub auto_power_on_verified: Option<bool>,
}

/// Write power configuration files under `root` (use `/` for the live host, or `/mnt/target` during install).
/// When `live` is true on Linux, also applies runtime systemd/sysfs changes.
pub async fn apply_to_root(root: &Path, cfg: &PowerProfileConfig, live: bool) -> Result<PowerApplyReport, CoreError> {
    cfg.validate()?;
    let mut applied = Vec::new();
    let mut warnings = Vec::new();

    // 1. logind drop-in
    let logind_path = root.join("etc/systemd/logind.conf.d/feather-power.conf");
    write_file_create_parents(&logind_path, &render_logind_dropin(cfg)).await?;
    applied.push(logind_path.display().to_string());

    // 2. watchdog drop-in
    let watchdog_path = root.join("etc/systemd/system.conf.d/feather-watchdog.conf");
    if let Some(content) = render_watchdog_dropin(cfg) {
        write_file_create_parents(&watchdog_path, &content).await?;
        applied.push(watchdog_path.display().to_string());
    } else if watchdog_path.exists() {
        let _ = tokio::fs::remove_file(&watchdog_path).await;
    }

    // 3. sysctl panic reboot
    let sysctl_path = root.join("etc/sysctl.d/90-feather-power.conf");
    write_file_create_parents(&sysctl_path, &render_sysctl_panic()).await?;
    applied.push(sysctl_path.display().to_string());

    // 4. Wake-on-LAN .link units
    for iface in &cfg.wol_interfaces {
        let link_path = root.join(format!("etc/systemd/network/20-feather-wol-{iface}.link"));
        write_file_create_parents(&link_path, &render_wol_link(iface)?).await?;
        applied.push(link_path.display().to_string());
    }

    // 5. Battery charge limit udev rule
    let udev_path = root.join("etc/udev/rules.d/90-feather-battery-limit.rules");
    if let Some(limit) = cfg.battery_charge_limit {
        write_file_create_parents(&udev_path, &render_battery_limit_udev(limit)?).await?;
        applied.push(udev_path.display().to_string());
    } else if udev_path.exists() {
        let _ = tokio::fs::remove_file(&udev_path).await;
    }

    // 6. Persist structured profile JSON in /var/lib/featheros/power-profile.json
    let state_path = root.join("var/lib/featheros/power-profile.json");
    let serialized = serde_json::to_string_pretty(cfg)
        .map_err(|e| CoreError::internal(format!("serialize power profile: {e}")))?;
    write_file_create_parents(&state_path, &serialized).await?;
    applied.push(state_path.display().to_string());

    // 7. Sleep target masks (symlink to /dev/null on Unix when writing target root, or systemctl mask live)
    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut auto_power_on_verified = None;
    if live {
        #[cfg(target_os = "linux")]
        {
            use std::time::Duration;
            let verb = if cfg.never_sleep { "mask" } else { "unmask" };
            let args = vec![
                verb.to_string(),
                "sleep.target".into(),
                "suspend.target".into(),
                "hibernate.target".into(),
                "hybrid-sleep.target".into(),
            ];
            if let Err(err) = crate::exec::run("systemctl", &args, None, Duration::from_secs(15)).await {
                warnings.push(format!("could not {verb} sleep targets: {err}"));
            }
            if let Some(limit) = cfg.battery_charge_limit {
                let cap = probe();
                if let Some(path) = cap.charge_limit_path
                    && let Err(err) = tokio::fs::write(&path, format!("{limit}\n")).await
                {
                    warnings.push(format!("could not apply battery charge limit live: {err}"));
                }
            }
            if cfg.auto_power_on {
                match set_firmware_auto_power_on(true) {
                    Ok(verified) => auto_power_on_verified = Some(verified),
                    Err(err) => warnings.push(err.message),
                }
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            warnings.push("live power-profile activation requires Linux; configuration files were written only".into());
        }
    }

    Ok(PowerApplyReport {
        applied_files: applied,
        warnings,
        auto_power_on_verified,
    })
}

async fn write_file_create_parents(path: &Path, content: &str) -> Result<(), CoreError> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| CoreError::internal(format!("cannot create {}: {e}", parent.display())))?;
    }
    tokio::fs::write(path, content)
        .await
        .map_err(|e| CoreError::internal(format!("cannot write {}: {e}", path.display())))
}

/// Probe real power and device capabilities on this machine.
pub fn probe() -> PowerCapabilities {
    #[cfg(target_os = "linux")]
    {
        probe_linux(Path::new("/sys"), Path::new("/proc"), Path::new("/dev"))
    }
    #[cfg(not(target_os = "linux"))]
    {
        PowerCapabilities {
            platform: std::env::consts::OS.into(),
            device_kind: DeviceKind::Unknown,
            device_label: format!("{} host (Linux hardware sensors unavailable)", std::env::consts::OS),
            vendor: None,
            product_name: None,
            has_lid_switch: false,
            lid_state: None,
            has_battery: false,
            battery_name: None,
            battery_percent: None,
            battery_status: None,
            ac_online: None,
            charge_limit_supported: false,
            charge_limit_current: None,
            charge_limit_path: None,
            auto_power_on: AutoPowerOnCapability::ManualBios {
                vendor_hint: None,
                steps: bios_steps_for_vendor(None),
            },
            has_watchdog: false,
            watchdog_device: None,
            wol_interfaces: Vec::new(),
            external_ups: None,
            performance_profiles: vec![
                PerformanceProfile::Quiet,
                PerformanceProfile::Balanced,
                PerformanceProfile::Fast,
            ],
        }
    }
}

/// Inspect sysfs/procfs/devfs rooted at custom paths (also directly unit-testable with tempdirs!).
pub fn probe_linux(sys: &Path, proc_dir: &Path, dev: &Path) -> PowerCapabilities {
    let vendor = read_trimmed(sys.join("class/dmi/id/sys_vendor"));
    let product_name = read_trimmed(sys.join("class/dmi/id/product_name"));
    let chassis_type = read_trimmed(sys.join("class/dmi/id/chassis_type")).and_then(|s| s.parse::<u16>().ok());
    let is_vm = is_virtualized(vendor.as_deref(), product_name.as_deref());

    let (has_lid_switch, lid_state) = detect_lid(proc_dir);
    let battery = detect_power_supplies(sys);
    let device_kind = DeviceKind::classify(chassis_type, has_lid_switch, battery.has_battery, is_vm);

    let auto_power_on = detect_firmware_auto_power_on(sys, vendor.as_deref());
    let watchdog_device = if dev.join("watchdog0").exists() {
        Some("/dev/watchdog0".into())
    } else if dev.join("watchdog").exists() {
        Some("/dev/watchdog".into())
    } else {
        None
    };

    let wol_interfaces = detect_wol_interfaces(sys);

    PowerCapabilities {
        platform: "linux".into(),
        device_kind,
        device_label: device_kind.label().into(),
        vendor,
        product_name,
        has_lid_switch,
        lid_state,
        has_battery: battery.has_battery,
        battery_name: battery.battery_name,
        battery_percent: battery.battery_percent,
        battery_status: battery.battery_status,
        ac_online: battery.ac_online,
        charge_limit_supported: battery.charge_limit_path.is_some(),
        charge_limit_current: battery.charge_limit_current,
        charge_limit_path: battery.charge_limit_path,
        auto_power_on,
        has_watchdog: watchdog_device.is_some(),
        watchdog_device,
        wol_interfaces,
        external_ups: None,
        performance_profiles: vec![
            PerformanceProfile::Quiet,
            PerformanceProfile::Balanced,
            PerformanceProfile::Fast,
        ],
    }
}

/// Attempt to toggle the firmware "Power on with AC" setting and read it back to verify.
pub fn set_firmware_auto_power_on(enable: bool) -> Result<bool, CoreError> {
    #[cfg(not(target_os = "linux"))]
    {
        let _ = enable;
        Err(CoreError::unavailable("firmware power-on control is only available on Linux"))
    }
    #[cfg(target_os = "linux")]
    {
        let cap = detect_firmware_auto_power_on(Path::new("/sys"), read_trimmed(PathBuf::from("/sys/class/dmi/id/sys_vendor")).as_deref());
        let AutoPowerOnCapability::Supported { attribute_path, enable_value, .. } = cap else {
            return Err(CoreError::unavailable(
                "this motherboard does not expose AC power-loss recovery to Linux; set it in BIOS instead",
            ));
        };
        let target_value = if enable { enable_value.as_str() } else { "Disable" };
        std::fs::write(&attribute_path, format!("{target_value}\n"))
            .map_err(|e| CoreError::internal(format!("failed to write firmware setting: {e}")))?;
        let readback = read_trimmed(PathBuf::from(&attribute_path)).unwrap_or_default();
        Ok(is_enabled_value(&readback))
    }
}

fn read_trimmed(path: PathBuf) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn is_virtualized(vendor: Option<&str>, product: Option<&str>) -> bool {
    let combined = format!("{} {}", vendor.unwrap_or_default(), product.unwrap_or_default()).to_ascii_lowercase();
    ["qemu", "kvm", "vmware", "virtualbox", "hyper-v", "xen", "bochs", "parallels"]
        .iter()
        .any(|needle| combined.contains(needle))
}

fn detect_lid(proc_dir: &Path) -> (bool, Option<String>) {
    let lid_root = proc_dir.join("acpi/button/lid");
    let Ok(entries) = std::fs::read_dir(lid_root) else {
        return (false, None);
    };
    for entry in entries.flatten() {
        let state_file = entry.path().join("state");
        if let Some(text) = read_trimmed(state_file) {
            let state = text.split(':').nth(1).map(|s| s.trim().to_owned()).unwrap_or(text);
            return (true, Some(state));
        }
    }
    (false, None)
}

struct BatteryProbe {
    has_battery: bool,
    battery_name: Option<String>,
    battery_percent: Option<u8>,
    battery_status: Option<String>,
    ac_online: Option<bool>,
    charge_limit_current: Option<u8>,
    charge_limit_path: Option<String>,
}

fn detect_power_supplies(sys: &Path) -> BatteryProbe {
    let mut out = BatteryProbe {
        has_battery: false,
        battery_name: None,
        battery_percent: None,
        battery_status: None,
        ac_online: None,
        charge_limit_current: None,
        charge_limit_path: None,
    };
    let Ok(entries) = std::fs::read_dir(sys.join("class/power_supply")) else {
        return out;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let kind = read_trimmed(p.join("type")).unwrap_or_default();
        if kind.eq_ignore_ascii_case("Mains") {
            if let Some(online) = read_trimmed(p.join("online")) {
                out.ac_online = Some(online == "1");
            }
        } else if kind.eq_ignore_ascii_case("Battery") && !out.has_battery {
            out.has_battery = true;
            out.battery_name = entry.file_name().to_str().map(str::to_owned);
            out.battery_percent = read_trimmed(p.join("capacity")).and_then(|s| s.parse::<u8>().ok());
            out.battery_status = read_trimmed(p.join("status"));
            let threshold = p.join("charge_control_end_threshold");
            if threshold.exists() {
                out.charge_limit_current = read_trimmed(threshold.clone()).and_then(|s| s.parse::<u8>().ok());
                out.charge_limit_path = Some(threshold.display().to_string());
            }
        }
    }
    out
}

fn is_enabled_value(val: &str) -> bool {
    let lower = val.trim().to_ascii_lowercase();
    matches!(lower.as_str(), "enable" | "enabled" | "on" | "poweron" | "power on" | "1" | "true")
}

/// Inspect `/sys/class/firmware-attributes/*` (Lenovo thinklmi, Dell dell-wmi-sysman, HP bioscfg).
fn detect_firmware_auto_power_on(sys: &Path, vendor: Option<&str>) -> AutoPowerOnCapability {
    let fw_root = sys.join("class/firmware-attributes");
    let candidates = [
        ("PowerOnWithACAttach", "Enable"),
        ("ACPowerRecovery", "On"),
        ("AfterPowerLoss", "PowerOn"),
        ("RestoreACPowerLoss", "PowerOn"),
    ];
    if let Ok(drivers) = std::fs::read_dir(fw_root) {
        for drv in drivers.flatten() {
            let backend = drv.file_name().to_string_lossy().to_string();
            let attrs = drv.path().join("attributes");
            for (attr_name, enable_val) in candidates {
                let current = attrs.join(attr_name).join("current_value");
                if let Some(val) = read_trimmed(current.clone()) {
                    return AutoPowerOnCapability::Supported {
                        enabled: is_enabled_value(&val),
                        backend,
                        attribute_path: current.display().to_string(),
                        current_value: val,
                        enable_value: enable_val.into(),
                    };
                }
            }
        }
    }
    AutoPowerOnCapability::ManualBios {
        vendor_hint: vendor.map(str::to_owned),
        steps: bios_steps_for_vendor(vendor),
    }
}

fn detect_wol_interfaces(sys: &Path) -> Vec<WolInterface> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(sys.join("class/net")) else {
        return out;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name == "lo" || name.starts_with("docker") || name.starts_with("veth") || name.starts_with("br-") || name.starts_with("wl") {
            continue;
        }
        // Only physical Ethernet devices (those backed by a hardware `device` symlink).
        if !entry.path().join("device").exists() {
            continue;
        }
        let wakeup = read_trimmed(entry.path().join("device/power/wakeup"));
        out.push(WolInterface {
            name,
            supported: wakeup.is_some(),
            enabled: wakeup.as_deref() == Some("enabled"),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_devices_accurately() {
        assert_eq!(DeviceKind::classify(Some(10), true, true, false), DeviceKind::Laptop);
        assert_eq!(DeviceKind::classify(Some(35), false, false, false), DeviceKind::MiniPc);
        assert_eq!(DeviceKind::classify(Some(23), false, false, false), DeviceKind::Server);
        assert_eq!(DeviceKind::classify(Some(3), false, false, false), DeviceKind::Desktop);
        assert_eq!(DeviceKind::classify(Some(3), false, false, true), DeviceKind::Vm);
        assert_eq!(DeviceKind::classify(None, true, false, false), DeviceKind::Laptop);
    }

    #[test]
    fn probes_synthetic_thinkpad_sysfs() {
        let tmp = std::env::temp_dir().join(format!("feather-power-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let sys = tmp.join("sys");
        let proc_dir = tmp.join("proc");
        let dev = tmp.join("dev");

        std::fs::create_dir_all(sys.join("class/dmi/id")).unwrap();
        std::fs::write(sys.join("class/dmi/id/sys_vendor"), "LENOVO\n").unwrap();
        std::fs::write(sys.join("class/dmi/id/product_name"), "ThinkPad T480\n").unwrap();
        std::fs::write(sys.join("class/dmi/id/chassis_type"), "10\n").unwrap();

        std::fs::create_dir_all(proc_dir.join("acpi/button/lid/LID")).unwrap();
        std::fs::write(proc_dir.join("acpi/button/lid/LID/state"), "state:      open\n").unwrap();

        std::fs::create_dir_all(sys.join("class/power_supply/BAT0")).unwrap();
        std::fs::write(sys.join("class/power_supply/BAT0/type"), "Battery\n").unwrap();
        std::fs::write(sys.join("class/power_supply/BAT0/capacity"), "84\n").unwrap();
        std::fs::write(sys.join("class/power_supply/BAT0/status"), "Charging\n").unwrap();
        std::fs::write(sys.join("class/power_supply/BAT0/charge_control_end_threshold"), "80\n").unwrap();

        std::fs::create_dir_all(sys.join("class/power_supply/AC")).unwrap();
        std::fs::write(sys.join("class/power_supply/AC/type"), "Mains\n").unwrap();
        std::fs::write(sys.join("class/power_supply/AC/online"), "1\n").unwrap();

        std::fs::create_dir_all(sys.join("class/firmware-attributes/thinklmi/attributes/PowerOnWithACAttach")).unwrap();
        std::fs::write(
            sys.join("class/firmware-attributes/thinklmi/attributes/PowerOnWithACAttach/current_value"),
            "Disable\n",
        )
        .unwrap();

        std::fs::create_dir_all(&dev).unwrap();
        std::fs::write(dev.join("watchdog0"), "").unwrap();

        let cap = probe_linux(&sys, &proc_dir, &dev);
        assert_eq!(cap.device_kind, DeviceKind::Laptop);
        assert!(cap.has_lid_switch);
        assert_eq!(cap.lid_state.as_deref(), Some("open"));
        assert!(cap.has_battery);
        assert_eq!(cap.battery_percent, Some(84));
        assert_eq!(cap.ac_online, Some(true));
        assert!(cap.charge_limit_supported);
        assert_eq!(cap.charge_limit_current, Some(80));
        assert!(cap.has_watchdog);
        assert!(matches!(
            cap.auto_power_on,
            AutoPowerOnCapability::Supported { enabled: false, ref backend, .. } if backend == "thinklmi"
        ));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn validates_and_renders_power_configs() {
        let mut cfg = PowerProfileConfig { wol_interfaces: vec!["enp1s0".into()], ..Default::default() };
        assert!(cfg.validate().is_ok());

        let logind = render_logind_dropin(&cfg);
        assert!(logind.contains("HandleLidSwitch=ignore"));
        assert!(logind.contains("HandleSuspendKey=ignore"));

        let wol = render_wol_link("enp1s0").unwrap();
        assert!(wol.contains("WakeOnLan=magic"));
        assert!(render_wol_link("../bad").is_err());

        cfg.battery_charge_limit = Some(75);
        assert!(cfg.validate().is_err());
        cfg.battery_charge_limit = Some(80);
        cfg.battery_shutdown_percent = 3;
        assert!(cfg.validate().is_err());
    }

    #[tokio::test]
    async fn applies_power_files_to_target_root() {
        let tmp = std::env::temp_dir().join(format!("feather-power-apply-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let cfg = PowerProfileConfig { wol_interfaces: vec!["eth0".into()], ..Default::default() };

        let report = apply_to_root(&tmp, &cfg, false).await.unwrap();
        assert!(report.warnings.is_empty());
        assert!(tmp.join("etc/systemd/logind.conf.d/feather-power.conf").exists());
        assert!(tmp.join("etc/systemd/system.conf.d/feather-watchdog.conf").exists());
        assert!(tmp.join("etc/sysctl.d/90-feather-power.conf").exists());
        assert!(tmp.join("etc/systemd/network/20-feather-wol-eth0.link").exists());
        assert!(tmp.join("etc/udev/rules.d/90-feather-battery-limit.rules").exists());
        assert!(tmp.join("var/lib/featheros/power-profile.json").exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
