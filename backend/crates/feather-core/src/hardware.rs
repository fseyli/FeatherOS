//! Shared hardware probes for the installer and the desktop compatibility report.
//!
//! Uses `sysinfo`, Linux sysfs/procfs/efivars, and `crate::power::probe()`.
//! Never fabricates sensors, TPM, Secure Boot, or GPU acceleration.

use std::path::Path;

use crate::power::{self, PowerCapabilities};
use serde::Serialize;
use sysinfo::{Components, System};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompatNote {
    /// "blocking", "warning", or "optional"
    pub severity: String,
    pub title: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CpuInfo {
    pub model: String,
    pub architecture: String,
    pub physical_cores: usize,
    pub logical_threads: usize,
    pub virtualization: Option<String>,
    pub iommu: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryInfo {
    pub total_bytes: u64,
    pub ecc: Option<bool>,
    pub recommendation: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuInfo {
    pub name: String,
    pub driver: Option<String>,
    pub hw_transcode: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NicInfo {
    pub name: String,
    pub kind: String, // "ethernet" | "wifi"
    pub driver: Option<String>,
    pub link_up: bool,
    pub speed_mbps: Option<u32>,
    pub mac: Option<String>,
    pub ipv4: Option<String>,
    pub ipv6: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FirmwareInfo {
    pub boot_mode: String, // "uefi" | "bios" | "unknown"
    pub vendor: Option<String>,
    pub version: Option<String>,
    pub secure_boot: Option<bool>,
    pub tpm_version: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SensorSummary {
    pub temperature_sensors: usize,
    pub rapl_power_available: bool,
    pub ups_detected: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareReport {
    pub os_platform: String,
    pub cpu: CpuInfo,
    pub memory: MemoryInfo,
    pub gpus: Vec<GpuInfo>,
    pub network: Vec<NicInfo>,
    pub firmware: FirmwareInfo,
    pub sensors: SensorSummary,
    pub power: PowerCapabilities,
    pub notes: Vec<CompatNote>,
    pub blocking_count: usize,
    pub warning_count: usize,
    pub optional_count: usize,
}

pub fn probe_hardware() -> HardwareReport {
    let mut sys = System::new_all();
    sys.refresh_cpu_all();
    sys.refresh_memory();

    let cpu_model = sys
        .cpus()
        .first()
        .map(|c| c.brand().trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Unknown processor".into());
    let physical_cores = System::physical_core_count().unwrap_or_else(|| sys.cpus().len().max(1));
    let logical_threads = sys.cpus().len().max(1);
    let (virtualization, iommu) = detect_cpu_virt();

    let cpu = CpuInfo {
        model: cpu_model,
        architecture: std::env::consts::ARCH.into(),
        physical_cores,
        logical_threads,
        virtualization,
        iommu,
    };

    let total_bytes = sys.total_memory();
    let total_gib = total_bytes / (1024 * 1024 * 1024);
    let ecc = detect_ecc();
    let recommendation = if total_gib >= 16 {
        "All profiles + virtual machines".into()
    } else if total_gib >= 4 {
        "All core profiles and apps".into()
    } else if total_gib >= 2 {
        "Minimal / light profiles recommended".into()
    } else {
        "Below recommended 2 GB minimum".into()
    };
    let memory = MemoryInfo { total_bytes, ecc, recommendation };

    let gpus = detect_gpus();
    let network = detect_nics();
    let firmware = detect_firmware();
    let power = power::probe();

    let components = Components::new_with_refreshed_list();
    let rapl_power_available = Path::new("/sys/class/powercap/intel-rapl:0/energy_uj").exists();
    let sensors = SensorSummary {
        temperature_sensors: components.len(),
        rapl_power_available,
        ups_detected: power.external_ups.clone(),
    };

    let mut notes = Vec::new();
    if std::env::consts::ARCH != "x86_64" && std::env::consts::ARCH != "aarch64" {
        notes.push(CompatNote {
            severity: "blocking".into(),
            title: format!("Unsupported CPU architecture ({})", std::env::consts::ARCH),
            detail: "Feather OS images currently target x86_64 and ARM64.".into(),
        });
    }
    if total_bytes > 0 && total_bytes < 1024 * 1024 * 1024 {
        notes.push(CompatNote {
            severity: "blocking".into(),
            title: "Less than 1 GB of memory detected".into(),
            detail: "Feather OS requires at least 1 GB of RAM to install and run safely.".into(),
        });
    } else if total_bytes > 0 && total_bytes < 2 * 1024 * 1024 * 1024 {
        notes.push(CompatNote {
            severity: "warning".into(),
            title: "Low memory (under 2 GB)".into(),
            detail: "Use the Minimal profile and avoid ZFS/VMs to keep the system responsive.".into(),
        });
    }
    if firmware.secure_boot == Some(true) {
        notes.push(CompatNote {
            severity: "warning".into(),
            title: "Secure Boot is on — one extra step at the first restart".into(),
            detail: "OpenZFS uses a Feather-signed kernel module. At first reboot you will approve Feather's MOK once, or you can skip ZFS.".into(),
        });
    }
    if ecc == Some(false) {
        notes.push(CompatNote {
            severity: "warning".into(),
            title: "Memory is not ECC".into(),
            detail: "Fine for home use. ZFS still checksums every block and repairs from redundant disks.".into(),
        });
    }
    if firmware.tpm_version.is_none() {
        notes.push(CompatNote {
            severity: "optional".into(),
            title: "No TPM 2.0 detected".into(),
            detail: "System disk encryption is still supported with a passphrase/recovery key, without automatic TPM unlock.".into(),
        });
    }
    if !rapl_power_available {
        notes.push(CompatNote {
            severity: "optional".into(),
            title: "No hardware power sensor (RAPL)".into(),
            detail: "Power consumption figures will only be shown when a real sensor or UPS is attached.".into(),
        });
    }
    if sensors.ups_detected.is_none() && !power.has_battery {
        notes.push(CompatNote {
            severity: "optional".into(),
            title: "No UPS connected".into(),
            detail: "Plug in a USB UPS at any time and Feather will configure NUT automatically.".into(),
        });
    }

    let blocking_count = notes.iter().filter(|n| n.severity == "blocking").count();
    let warning_count = notes.iter().filter(|n| n.severity == "warning").count();
    let optional_count = notes.iter().filter(|n| n.severity == "optional").count();

    HardwareReport {
        os_platform: std::env::consts::OS.into(),
        cpu,
        memory,
        gpus,
        network,
        firmware,
        sensors,
        power,
        notes,
        blocking_count,
        warning_count,
        optional_count,
    }
}

fn detect_cpu_virt() -> (Option<String>, bool) {
    #[cfg(target_os = "linux")]
    {
        let cpuinfo = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
        let virt = if cpuinfo.contains(" vmx") {
            Some("Intel VT-x".into())
        } else if cpuinfo.contains(" svm") {
            Some("AMD-V".into())
        } else {
            None
        };
        let iommu = Path::new("/sys/kernel/iommu_groups")
            .read_dir()
            .map(|mut d| d.next().is_some())
            .unwrap_or(false);
        (virt, iommu)
    }
    #[cfg(not(target_os = "linux"))]
    {
        (None, false)
    }
}

fn detect_ecc() -> Option<bool> {
    #[cfg(target_os = "linux")]
    {
        let edac = Path::new("/sys/devices/system/edac/mc/mc0");
        if edac.exists() {
            return Some(true);
        }
        Some(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

fn detect_gpus() -> Vec<GpuInfo> {
    #[cfg(target_os = "linux")]
    {
        let mut out = Vec::new();
        let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
            return out;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with("card") || name.contains('-') {
                continue;
            }
            let dev = entry.path().join("device");
            let driver = std::fs::read_link(dev.join("driver"))
                .ok()
                .and_then(|p| p.file_name().map(|s| s.to_string_lossy().to_string()));
            let vendor = std::fs::read_to_string(dev.join("vendor")).unwrap_or_default().trim().to_owned();
            let device = std::fs::read_to_string(dev.join("device")).unwrap_or_default().trim().to_owned();
            let (label, transcode) = match vendor.as_str() {
                "0x8086" => ("Intel Graphics".to_owned(), Some("Quick Sync (VA-API)".into())),
                "0x1002" => ("AMD Radeon Graphics".to_owned(), Some("VA-API / VCN".into())),
                "0x10de" => ("NVIDIA Graphics".to_owned(), Some("NVENC (requires driver module)".into())),
                _ => (format!("Display adapter {vendor}:{device}"), None),
            };
            out.push(GpuInfo { name: label, driver, hw_transcode: transcode });
        }
        out
    }
    #[cfg(not(target_os = "linux"))]
    {
        Vec::new()
    }
}

fn detect_nics() -> Vec<NicInfo> {
    #[cfg(target_os = "linux")]
    {
        let mut out = Vec::new();
        let Ok(entries) = std::fs::read_dir("/sys/class/net") else {
            return out;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name == "lo" || name.starts_with("docker") || name.starts_with("veth") || name.starts_with("br-") {
                continue;
            }
            let p = entry.path();
            if !p.join("device").exists() {
                continue;
            }
            let kind = if p.join("wireless").exists() || name.starts_with("wl") {
                "wifi"
            } else {
                "ethernet"
            };
            let driver = std::fs::read_link(p.join("device/driver"))
                .ok()
                .and_then(|d| d.file_name().map(|s| s.to_string_lossy().to_string()));
            let link_up = std::fs::read_to_string(p.join("carrier"))
                .ok()
                .is_some_and(|s| s.trim() == "1");
            let speed_mbps = std::fs::read_to_string(p.join("speed"))
                .ok()
                .and_then(|s| s.trim().parse::<i32>().ok())
                .filter(|&v| v > 0)
                .map(|v| v as u32);
            let mac = std::fs::read_to_string(p.join("address"))
                .ok()
                .map(|s| s.trim().to_owned());
            out.push(NicInfo {
                name,
                kind: kind.into(),
                driver,
                link_up,
                speed_mbps,
                mac,
                ipv4: None,
                ipv6: None,
            });
        }
        out.sort_by(|a, b| a.kind.cmp(&b.kind).then(a.name.cmp(&b.name)));
        out
    }
    #[cfg(not(target_os = "linux"))]
    {
        Vec::new()
    }
}

fn detect_firmware() -> FirmwareInfo {
    #[cfg(target_os = "linux")]
    {
        let uefi = Path::new("/sys/firmware/efi").exists();
        let vendor = std::fs::read_to_string("/sys/class/dmi/id/bios_vendor")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let version = std::fs::read_to_string("/sys/class/dmi/id/bios_version")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let secure_boot = detect_secure_boot();
        let tpm_version = if Path::new("/sys/class/tpm/tpm0").exists() {
            let major = std::fs::read_to_string("/sys/class/tpm/tpm0/tpm_version_major")
                .ok()
                .map(|s| s.trim().to_owned());
            Some(match major.as_deref() {
                Some("2") => "2.0".into(),
                Some(v) => v.into(),
                None => "present".into(),
            })
        } else {
            None
        };
        FirmwareInfo {
            boot_mode: if uefi { "uefi".into() } else { "bios".into() },
            vendor,
            version,
            secure_boot,
            tpm_version,
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        FirmwareInfo {
            boot_mode: "unknown".into(),
            vendor: None,
            version: None,
            secure_boot: None,
            tpm_version: None,
        }
    }
}

#[cfg(target_os = "linux")]
fn detect_secure_boot() -> Option<bool> {
    let dir = std::fs::read_dir("/sys/firmware/efi/efivars").ok()?;
    for entry in dir.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("SecureBoot-") {
            let bytes = std::fs::read(entry.path()).ok()?;
            // EFI variable format: 4-byte attributes header + 1-byte value
            return bytes.get(4).map(|&b| b == 1);
        }
    }
    None
}
