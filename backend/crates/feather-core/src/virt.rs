//! Virtualization (KVM/libvirt/Incus), systemd-sysext modules, and GPU/IOMMU probing (M8).
//!
//! Never fabricates hypervisor or GPU presence: probes real Linux `/dev/kvm`,
//! `virsh`, `incus`, `lspci`, `/sys/kernel/iommu_groups`, and `/var/lib/extensions`.

use std::{fs, path::Path, time::Duration};

use serde::{Deserialize, Serialize};

use crate::{CoreError, exec};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SysextModule {
    pub name: String,
    pub label: String,
    pub description: String,
    pub installed: bool,
    pub merged: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuDevice {
    pub pci_address: String,
    pub vendor: String,
    pub model: String,
    pub driver: Option<String>,
    pub iommu_group: Option<u32>,
    pub passthrough_ready: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveVm {
    pub name: String,
    pub state: String,
    pub runtime: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VirtHostStatus {
    pub kvm_available: bool,
    pub libvirt_available: bool,
    pub incus_available: bool,
    pub iommu_enabled: bool,
    pub note: Option<String>,
    pub sysexts: Vec<SysextModule>,
    pub gpus: Vec<GpuDevice>,
    pub live_vms: Vec<LiveVm>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmSpec {
    pub name: String,
    pub os_label: String,
    pub vcpus: u32,
    pub memory_mb: u32,
    pub disk_gb: u32,
    pub iso_path: Option<String>,
    /// `"uefi"` or `"bios"`
    pub firmware: String,
    /// Optional PCI address e.g. `"0000:01:00.0"`
    pub gpu_pci: Option<String>,
}

pub fn valid_vm_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 48
        && name.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

pub fn valid_pci_address(addr: &str) -> bool {
    // Standard `dddd:bb:dd.f`, e.g. `0000:01:00.0`
    let parts: Vec<&str> = addr.split(':').collect();
    if parts.len() != 3 || parts[0].len() != 4 || parts[1].len() != 2 {
        return false;
    }
    let Some((dev, func)) = parts[2].split_once('.') else {
        return false;
    };
    dev.len() == 2
        && func.len() == 1
        && parts[0].chars().all(|c| c.is_ascii_hexdigit())
        && parts[1].chars().all(|c| c.is_ascii_hexdigit())
        && dev.chars().all(|c| c.is_ascii_hexdigit())
        && func.chars().all(|c| c.is_ascii_hexdigit())
}

pub fn validate_vm_spec(spec: &VmSpec) -> Result<(), CoreError> {
    if !valid_vm_name(&spec.name) {
        return Err(CoreError::bad("VM name must be 1–48 alphanumeric, `-`, or `_` characters"));
    }
    if !(1..=64).contains(&spec.vcpus) {
        return Err(CoreError::bad("vCPUs must be between 1 and 64"));
    }
    if !(256..=524_288).contains(&spec.memory_mb) {
        return Err(CoreError::bad("memory must be between 256 MiB and 512 GiB"));
    }
    if !(4..=16_384).contains(&spec.disk_gb) {
        return Err(CoreError::bad("disk size must be between 4 GB and 16 TB"));
    }
    if !matches!(spec.firmware.as_str(), "uefi" | "bios") {
        return Err(CoreError::bad("firmware must be `uefi` or `bios`"));
    }
    if let Some(iso) = spec.iso_path.as_deref().filter(|s| !s.is_empty())
        && (!iso.starts_with('/') || iso.contains("..") || iso.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | '&' | '"')))
    {
        return Err(CoreError::bad("invalid ISO path"));
    }
    if let Some(pci) = spec.gpu_pci.as_deref().filter(|s| !s.is_empty())
        && !valid_pci_address(pci)
    {
        return Err(CoreError::bad("GPU PCI address must look like 0000:01:00.0"));
    }
    Ok(())
}

/// Render an injection-safe libvirt domain XML definition for a KVM virtual machine.
pub fn render_domain_xml(spec: &VmSpec, disk_path: &str) -> Result<String, CoreError> {
    validate_vm_spec(spec)?;
    if !disk_path.starts_with('/') || disk_path.contains("..") || disk_path.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | '&' | '"')) {
        return Err(CoreError::bad("invalid VM disk path"));
    }
    let fw_attr = if spec.firmware == "uefi" { " firmware='efi'" } else { "" };
    let iso_block = match spec.iso_path.as_deref().filter(|s| !s.is_empty()) {
        Some(iso) => format!(
            "    <disk type='file' device='cdrom'>\n      <driver name='qemu' type='raw'/>\n      <source file='{iso}'/>\n      <target dev='sda' bus='sata'/>\n      <readonly/>\n    </disk>\n"
        ),
        None => String::new(),
    };
    let gpu_block = match spec.gpu_pci.as_deref().filter(|s| !s.is_empty()) {
        Some(pci) => {
            let p: Vec<&str> = pci.split(':').collect();
            let (slot, func) = p[2].split_once('.').unwrap_or(("00", "0"));
            format!(
                "    <hostdev mode='subsystem' type='pci' managed='yes'>\n      <source>\n        <address domain='0x{}' bus='0x{}' slot='0x{}' function='0x{}'/>\n      </source>\n    </hostdev>\n",
                p[0], p[1], slot, func
            )
        }
        None => String::new(),
    };

    Ok(format!(
        "<domain type='kvm'>\n  <name>{}</name>\n  <memory unit='MiB'>{}</memory>\n  <vcpu>{}</vcpu>\n  <os{fw_attr}>\n    <type arch='x86_64' machine='q35'>hvm</type>\n  </os>\n  <features><acpi/><apic/></features>\n  <cpu mode='host-passthrough'/>\n  <devices>\n    <disk type='file' device='disk'>\n      <driver name='qemu' type='qcow2' discard='unmap'/>\n      <source file='{disk_path}'/>\n      <target dev='vda' bus='virtio'/>\n    </disk>\n{iso_block}{gpu_block}    <interface type='network'>\n      <source network='default'/>\n      <model type='virtio'/>\n    </interface>\n    <graphics type='vnc' port='-1' autoport='yes' listen='127.0.0.1'/>\n    <console type='pty'/>\n  </devices>\n</domain>\n",
        spec.name, spec.memory_mb, spec.vcpus
    ))
}

/// Pure parser for `virsh list --all` text output.
pub fn parse_virsh_list(output: &str) -> Vec<LiveVm> {
    let mut out = Vec::new();
    for line in output.lines().skip(2) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let _id = parts.next();
        let Some(name) = parts.next() else { continue };
        let state: String = parts.collect::<Vec<_>>().join(" ");
        if !name.is_empty() && !state.is_empty() {
            out.push(LiveVm {
                name: name.to_owned(),
                state,
                runtime: "kvm".into(),
            });
        }
    }
    out
}

/// Pure parser for `lspci -Dnnk` output extracting VGA / 3D / Display controllers.
pub fn parse_lspci_gpus(output: &str) -> Vec<GpuDevice> {
    let mut gpus = Vec::new();
    let mut current: Option<GpuDevice> = None;

    for line in output.lines() {
        if !line.starts_with('\t') && !line.starts_with(' ') {
            if let Some(prev) = current.take() {
                gpus.push(prev);
            }
            // Example: `0000:01:00.0 VGA compatible controller [0300]: NVIDIA Corporation ...`
            if let Some((addr, rest)) = line.split_once(' ')
                && valid_pci_address(addr)
                && (rest.contains("[0300]") || rest.contains("[0302]") || rest.contains("[0380]"))
            {
                let desc = rest.split_once("]: ").map(|(_, d)| d).unwrap_or(rest).trim();
                let lower = desc.to_ascii_lowercase();
                let vendor = if lower.contains("nvidia") || lower.contains("[10de:") {
                    "NVIDIA"
                } else if lower.contains("intel") || lower.contains("[8086:") {
                    "Intel"
                } else if lower.contains("amd") || lower.contains("radeon") || lower.contains("advanced micro devices") || lower.contains("[1002:") {
                    "AMD"
                } else {
                    "GPU"
                };
                current = Some(GpuDevice {
                    pci_address: addr.to_owned(),
                    vendor: vendor.into(),
                    model: desc.to_owned(),
                    driver: None,
                    iommu_group: None,
                    passthrough_ready: false,
                });
            }
        } else if let Some(gpu) = current.as_mut()
            && let Some(drv) = line.trim().strip_prefix("Kernel driver in use:").map(str::trim)
        {
            gpu.driver = Some(drv.to_owned());
            gpu.passthrough_ready = drv == "vfio-pci";
        }
    }
    if let Some(last) = current {
        gpus.push(last);
    }
    gpus
}

/// Probe KVM, libvirt, Incus, IOMMU, GPUs, and systemd-sysext modules on the host.
pub async fn probe_host() -> VirtHostStatus {
    let default_sysexts = vec![
        SysextModule {
            name: "feather-virt".into(),
            label: "Virtualization (KVM / libvirt / Incus)".into(),
            description: "Adds QEMU/KVM, libvirtd, OVMF UEFI firmware, and Incus system containers.".into(),
            installed: Path::new("/var/lib/extensions/feather-virt.raw").exists(),
            merged: Path::new("/usr/bin/virsh").exists(),
        },
        SysextModule {
            name: "feather-gpu".into(),
            label: "GPU Drivers & Hardware Transcoding".into(),
            description: "Adds VA-API / Intel QSV / AMD ROCm / NVIDIA container toolkit extensions.".into(),
            installed: Path::new("/var/lib/extensions/feather-gpu.raw").exists(),
            merged: Path::new("/dev/dri").exists(),
        },
        SysextModule {
            name: "feather-ai".into(),
            label: "Local AI Runtime (Optional)".into(),
            description: "Adds local inference runtime extension without bloating the base OS image.".into(),
            installed: Path::new("/var/lib/extensions/feather-ai.raw").exists(),
            merged: false,
        },
    ];

    if cfg!(not(target_os = "linux")) {
        return VirtHostStatus {
            kvm_available: false,
            libvirt_available: false,
            incus_available: false,
            iommu_enabled: false,
            note: Some("KVM/libvirt virtualization, PCI GPU passthrough, and systemd-sysext require a Debian 13 Linux host.".into()),
            sysexts: default_sysexts,
            gpus: Vec::new(),
            live_vms: Vec::new(),
        };
    }

    let kvm_available = Path::new("/dev/kvm").exists();
    let iommu_enabled = fs::read_dir("/sys/kernel/iommu_groups")
        .map(|mut d| d.next().is_some())
        .unwrap_or(false);

    let mut live_vms = Vec::new();
    let libvirt_available = match exec::run("virsh", &["list".into(), "--all".into()], None, Duration::from_secs(5)).await {
        Ok(out) if out.success() => {
            live_vms = parse_virsh_list(&out.stdout);
            true
        }
        _ => false,
    };
    let incus_available = exec::run("incus", &["version".into()], None, Duration::from_secs(3))
        .await
        .is_ok_and(|o| o.success());

    let mut gpus = match exec::run("lspci", &["-Dnnk".into()], None, Duration::from_secs(5)).await {
        Ok(out) if out.success() => parse_lspci_gpus(&out.stdout),
        _ => Vec::new(),
    };
    for gpu in &mut gpus {
        let link = format!("/sys/bus/pci/devices/{}/iommu_group", gpu.pci_address);
        if let Ok(target) = fs::read_link(link)
            && let Some(num) = target.file_name().and_then(|n| n.to_str()).and_then(|s| s.parse::<u32>().ok())
        {
            gpu.iommu_group = Some(num);
        }
    }

    VirtHostStatus {
        kvm_available,
        libvirt_available,
        incus_available,
        iommu_enabled,
        note: None,
        sysexts: default_sysexts,
        gpus,
        live_vms,
    }
}

pub async fn create_vm(spec: &VmSpec) -> Result<String, CoreError> {
    validate_vm_spec(spec)?;
    let disk_path = format!("/DATA/VMs/{}.qcow2", spec.name);
    let xml = render_domain_xml(spec, &disk_path)?;
    if cfg!(not(target_os = "linux")) {
        return Err(CoreError::unavailable("creating KVM virtual machines requires Linux with `qemu-img` and `virsh`"));
    }
    fs::create_dir_all("/DATA/VMs").map_err(|e| CoreError::internal(format!("mkdir /DATA/VMs: {e}")))?;
    let img = exec::run(
        "qemu-img",
        &["create".into(), "-f".into(), "qcow2".into(), disk_path.clone(), format!("{}G", spec.disk_gb)],
        None,
        Duration::from_secs(30),
    )
    .await?;
    if !img.success() {
        return Err(CoreError::internal(format!("qemu-img failed: {}", img.error_text())));
    }
    let def = exec::run("virsh", &["define".into(), "/dev/stdin".into()], Some(&xml), Duration::from_secs(15)).await?;
    if !def.success() {
        return Err(CoreError::internal(format!("virsh define failed: {}", def.error_text())));
    }
    Ok(disk_path)
}

pub async fn vm_action(name: &str, action: &str) -> Result<(), CoreError> {
    if !valid_vm_name(name) {
        return Err(CoreError::bad("invalid VM name"));
    }
    if !matches!(action, "start" | "shutdown" | "destroy" | "reboot" | "undefine") {
        return Err(CoreError::bad("invalid VM action"));
    }
    if cfg!(not(target_os = "linux")) {
        return Err(CoreError::unavailable("VM lifecycle actions require Linux with `virsh`"));
    }
    let out = exec::run("virsh", &[action.into(), name.into()], None, Duration::from_secs(30)).await?;
    if !out.success() {
        return Err(CoreError::bad(format!("virsh {action} failed: {}", out.error_text())));
    }
    Ok(())
}

pub async fn toggle_sysext(name: &str, enable: bool) -> Result<(), CoreError> {
    if !matches!(name, "feather-virt" | "feather-gpu" | "feather-ai") {
        return Err(CoreError::bad("unknown sysext module"));
    }
    if cfg!(not(target_os = "linux")) {
        return Err(CoreError::unavailable("systemd-sysext requires Linux"));
    }
    let sub = if enable { "merge" } else { "unmerge" };
    let out = exec::run("systemd-sysext", &[sub.into()], None, Duration::from_secs(30)).await?;
    if !out.success() {
        return Err(CoreError::internal(format!("systemd-sysext {sub} failed: {}", out.error_text())));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_libvirt_xml_and_rejects_injection() {
        let spec = VmSpec {
            name: "ubuntu-dev".into(),
            os_label: "Ubuntu 24.04".into(),
            vcpus: 4,
            memory_mb: 8192,
            disk_gb: 64,
            iso_path: Some("/DATA/ISOs/ubuntu.iso".into()),
            firmware: "uefi".into(),
            gpu_pci: Some("0000:01:00.0".into()),
        };
        let xml = render_domain_xml(&spec, "/DATA/VMs/ubuntu-dev.qcow2").unwrap();
        assert!(xml.contains("<name>ubuntu-dev</name>"));
        assert!(xml.contains("firmware='efi'"));
        assert!(xml.contains("domain='0x0000' bus='0x01' slot='0x00' function='0x0'"));

        let mut bad = spec.clone();
        bad.iso_path = Some("/DATA/a'/><evil/>".into());
        assert!(render_domain_xml(&bad, "/DATA/VMs/x.qcow2").is_err());
    }

    #[test]
    fn parses_virsh_list_and_lspci_gpus() {
        let virsh = "\
 Id   Name             State
----------------------------------
 1    ubuntu-dev       running
 -    windows-11       shut off
";
        let vms = parse_virsh_list(virsh);
        assert_eq!(vms.len(), 2);
        assert_eq!(vms[0].name, "ubuntu-dev");
        assert_eq!(vms[0].state, "running");
        assert_eq!(vms[1].state, "shut off");

        let lspci = "\
0000:00:02.0 VGA compatible controller [0300]: Intel Corporation Alder Lake-N [UHD Graphics] [8086:46d1]
\tSubsystem: Intel Corporation Device [8086:7270]
\tKernel driver in use: i915
0000:01:00.0 3D controller [0302]: NVIDIA Corporation GA106 [GeForce RTX 3060] [10de:2504]
\tKernel driver in use: vfio-pci
";
        let gpus = parse_lspci_gpus(lspci);
        assert_eq!(gpus.len(), 2);
        assert_eq!(gpus[0].vendor, "Intel");
        assert_eq!(gpus[0].driver.as_deref(), Some("i915"));
        assert!(!gpus[0].passthrough_ready);
        assert_eq!(gpus[1].vendor, "NVIDIA");
        assert!(gpus[1].passthrough_ready);
    }
}
