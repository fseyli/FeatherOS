//! Live system telemetry.
//!
//! A single background thread samples CPU, memory, disks, network interfaces
//! and thermal sensors with `sysinfo`, and publishes each sample on a
//! `tokio::sync::watch` channel. HTTP and WebSocket clients only read the
//! latest sample, so the cost of sampling does not grow with the number of
//! open dashboards.

use std::{
    collections::HashSet,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json,
    extract::{
        State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    response::Response,
};
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use sysinfo::{
    Components, CpuRefreshKind, DiskKind, Disks, MemoryRefreshKind, Networks, RefreshKind, System,
};
use tokio::sync::watch;

use crate::{auth::AuthUser, state::AppState};

// ---------------------------------------------------------------------------
// Wire format
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// Milliseconds since the Unix epoch when the sample was taken.
    pub ts: u64,
    pub host: HostInfo,
    pub cpu: CpuStats,
    pub memory: MemoryStats,
    /// 1, 5 and 15 minute load averages (zero on platforms without them).
    pub load: [f64; 3],
    pub disks: Vec<DiskStats>,
    pub network: NetworkStats,
    pub temperatures: Vec<TemperatureReading>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostInfo {
    pub hostname: String,
    pub os: String,
    pub kernel: String,
    pub arch: String,
    pub cpu_model: String,
    pub logical_cores: usize,
    pub uptime_secs: u64,
    pub boot_time: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CpuStats {
    /// Average usage across all cores, 0–100.
    pub usage: f32,
    pub per_core: Vec<f32>,
    pub frequency_mhz: u64,
    /// Package temperature in °C when a sensor is available.
    pub temperature: Option<f32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryStats {
    pub total: u64,
    pub used: u64,
    pub available: u64,
    pub swap_total: u64,
    pub swap_used: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskStats {
    pub name: String,
    pub mount_point: String,
    pub file_system: String,
    pub kind: &'static str,
    pub removable: bool,
    pub total: u64,
    pub available: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkStats {
    /// Combined throughput of physical interfaces, bytes per second.
    pub rx_bps: u64,
    pub tx_bps: u64,
    /// Name of the busiest physical interface since boot.
    pub primary: Option<String>,
    pub interfaces: Vec<InterfaceStats>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InterfaceStats {
    pub name: String,
    pub mac: String,
    pub addresses: Vec<String>,
    pub rx_bps: u64,
    pub tx_bps: u64,
    pub rx_total: u64,
    pub tx_total: u64,
    #[serde(rename = "virtual")]
    pub is_virtual: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct TemperatureReading {
    pub label: String,
    pub celsius: f32,
}

// ---------------------------------------------------------------------------
// Sampler
// ---------------------------------------------------------------------------

/// The `server_name` from the config, when set (shown instead of the hostname).
static SERVER_NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();

pub fn set_server_name(name: &str) {
    let n = name.trim();
    if !n.is_empty() {
        let _ = SERVER_NAME.set(n.chars().take(64).collect());
    }
}

struct Sampler {
    system: System,
    networks: Networks,
    disks: Disks,
    components: Components,
    last_network_refresh: Instant,
}

impl Sampler {
    fn new() -> Self {
        let system = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::everything())
                .with_memory(MemoryRefreshKind::everything()),
        );
        Self {
            system,
            networks: Networks::new_with_refreshed_list(),
            disks: Disks::new_with_refreshed_list(),
            components: Components::new_with_refreshed_list(),
            last_network_refresh: Instant::now(),
        }
    }

    fn sample(&mut self) -> Snapshot {
        self.system.refresh_cpu_specifics(CpuRefreshKind::everything());
        self.system.refresh_memory();
        self.disks.refresh(true);
        self.components.refresh(true);

        self.networks.refresh(true);
        let elapsed = self.last_network_refresh.elapsed().as_secs_f64().max(0.001);
        self.last_network_refresh = Instant::now();

        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or_default();

        let cpus = self.system.cpus();
        let host = HostInfo {
            hostname: SERVER_NAME.get().cloned().or_else(System::host_name).unwrap_or_else(|| "feather".into()),
            os: System::long_os_version().unwrap_or_else(|| "Unknown OS".into()),
            kernel: System::kernel_version().unwrap_or_default(),
            arch: System::cpu_arch(),
            cpu_model: cpus
                .first()
                .map(|c| c.brand().trim().to_owned())
                .unwrap_or_default(),
            logical_cores: cpus.len(),
            uptime_secs: System::uptime(),
            boot_time: System::boot_time(),
        };

        let temperatures: Vec<TemperatureReading> = self
            .components
            .list()
            .iter()
            .filter_map(|c| {
                c.temperature()
                    .filter(|t| t.is_finite() && *t > 0.0)
                    .map(|celsius| TemperatureReading {
                        label: c.label().to_owned(),
                        celsius,
                    })
            })
            .collect();

        let cpu = CpuStats {
            usage: self.system.global_cpu_usage(),
            per_core: cpus.iter().map(|c| c.cpu_usage()).collect(),
            frequency_mhz: cpus.iter().map(|c| c.frequency()).max().unwrap_or_default(),
            temperature: cpu_temperature(&temperatures),
        };

        let memory = MemoryStats {
            total: self.system.total_memory(),
            used: self.system.used_memory(),
            available: self.system.available_memory(),
            swap_total: self.system.total_swap(),
            swap_used: self.system.used_swap(),
        };

        let load = System::load_average();

        Snapshot {
            ts,
            host,
            cpu,
            memory,
            load: [load.one, load.five, load.fifteen],
            disks: self.collect_disks(),
            network: self.collect_network(elapsed),
            temperatures,
        }
    }

    fn collect_disks(&self) -> Vec<DiskStats> {
        const PSEUDO_FS: [&str; 8] = [
            "overlay", "squashfs", "tmpfs", "devtmpfs", "ramfs", "nsfs", "efivarfs", "fuse.lxcfs",
        ];
        let mut seen = HashSet::new();
        let mut disks: Vec<DiskStats> = self
            .disks
            .list()
            .iter()
            .filter_map(|disk| {
                let mount_point = disk.mount_point().to_string_lossy().into_owned();
                let file_system = disk.file_system().to_string_lossy().into_owned();
                let hidden_mount = ["/var/lib/docker", "/snap", "/run", "/proc", "/sys"]
                    .iter()
                    .any(|prefix| mount_point.starts_with(prefix));
                if disk.total_space() == 0
                    || hidden_mount
                    || PSEUDO_FS.contains(&file_system.as_str())
                    || !seen.insert(mount_point.clone())
                {
                    return None;
                }
                Some(DiskStats {
                    name: disk.name().to_string_lossy().into_owned(),
                    mount_point,
                    file_system,
                    kind: match disk.kind() {
                        DiskKind::HDD => "hdd",
                        DiskKind::SSD => "ssd",
                        _ => "unknown",
                    },
                    removable: disk.is_removable(),
                    total: disk.total_space(),
                    available: disk.available_space(),
                })
            })
            .collect();
        disks.sort_by(|a, b| a.mount_point.cmp(&b.mount_point));
        disks
    }

    fn collect_network(&self, elapsed: f64) -> NetworkStats {
        let mut interfaces: Vec<InterfaceStats> = self
            .networks
            .list()
            .iter()
            .map(|(name, data)| InterfaceStats {
                name: name.clone(),
                mac: data.mac_address().to_string(),
                addresses: data
                    .ip_networks()
                    .iter()
                    .map(|net| net.addr.to_string())
                    .collect(),
                rx_bps: (data.received() as f64 / elapsed) as u64,
                tx_bps: (data.transmitted() as f64 / elapsed) as u64,
                rx_total: data.total_received(),
                tx_total: data.total_transmitted(),
                is_virtual: is_virtual_interface(name),
            })
            .collect();
        interfaces.sort_by(|a, b| a.is_virtual.cmp(&b.is_virtual).then(a.name.cmp(&b.name)));

        let physical = interfaces.iter().filter(|i| !i.is_virtual);
        let rx_bps = physical.clone().map(|i| i.rx_bps).sum();
        let tx_bps = physical.clone().map(|i| i.tx_bps).sum();
        let primary = physical
            .max_by_key(|i| i.rx_total + i.tx_total)
            .map(|i| i.name.clone());

        NetworkStats {
            rx_bps,
            tx_bps,
            primary,
            interfaces,
        }
    }
}

fn is_virtual_interface(name: &str) -> bool {
    const PREFIXES: [&str; 12] = [
        "lo", "veth", "docker", "br-", "virbr", "vnet", "tap", "tun", "cni", "flannel", "kube",
        "Loopback",
    ];
    PREFIXES.iter().any(|p| name.starts_with(p))
}

/// Pick the reading that best represents the CPU package temperature.
fn cpu_temperature(readings: &[TemperatureReading]) -> Option<f32> {
    const PREFERRED: [&str; 5] = ["package id 0", "tctl", "tdie", "cpu", "coretemp"];
    for key in PREFERRED {
        if let Some(r) = readings
            .iter()
            .find(|r| r.label.to_ascii_lowercase().contains(key))
        {
            return Some(r.celsius);
        }
    }
    readings
        .iter()
        .filter(|r| {
            let label = r.label.to_ascii_lowercase();
            label.contains("core") || label.contains("k10temp")
        })
        .map(|r| r.celsius)
        .reduce(f32::max)
}

/// Start the sampler thread and return a receiver of the latest sample.
pub fn spawn_sampler(interval: Duration) -> watch::Receiver<Arc<Snapshot>> {
    let mut sampler = Sampler::new();
    // CPU usage is computed from the difference between two refreshes.
    std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
    let (tx, rx) = watch::channel(Arc::new(sampler.sample()));

    std::thread::Builder::new()
        .name("telemetry".into())
        .spawn(move || {
            loop {
                std::thread::sleep(interval);
                if tx.send(Arc::new(sampler.sample())).is_err() {
                    break;
                }
            }
        })
        .expect("failed to spawn telemetry thread");

    rx
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// `GET /api/telemetry/snapshot` — the latest sample as JSON.
pub async fn snapshot(_user: AuthUser, State(state): State<AppState>) -> Json<Snapshot> {
    Json(state.telemetry.borrow().as_ref().clone())
}

/// `GET /api/telemetry/ws` — pushes every new sample as a JSON text frame.
pub async fn ws(_user: AuthUser, State(state): State<AppState>, upgrade: WebSocketUpgrade) -> Response {
    let rx = state.telemetry.clone();
    upgrade.on_upgrade(move |socket| stream(socket, rx))
}

async fn stream(socket: WebSocket, mut rx: watch::Receiver<Arc<Snapshot>>) {
    let (mut sink, mut incoming) = socket.split();

    let mut sender = tokio::spawn(async move {
        loop {
            let payload = {
                let latest = rx.borrow_and_update();
                match serde_json::to_string(latest.as_ref()) {
                    Ok(json) => json,
                    Err(err) => {
                        tracing::error!(error = %err, "failed to serialise telemetry");
                        break;
                    }
                }
            };
            if sink.send(Message::Text(payload.into())).await.is_err() {
                break;
            }
            if rx.changed().await.is_err() {
                break;
            }
        }
    });

    // Read until the client goes away; pings are answered by axum.
    let mut receiver = tokio::spawn(async move {
        while let Some(Ok(message)) = incoming.next().await {
            if matches!(message, Message::Close(_)) {
                break;
            }
        }
    });

    tokio::select! {
        _ = &mut sender => receiver.abort(),
        _ = &mut receiver => sender.abort(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_interfaces() {
        assert!(is_virtual_interface("lo"));
        assert!(is_virtual_interface("veth12ab"));
        assert!(is_virtual_interface("docker0"));
        assert!(is_virtual_interface("br-5f1c"));
        assert!(!is_virtual_interface("eth0"));
        assert!(!is_virtual_interface("enp3s0"));
        assert!(!is_virtual_interface("tailscale0"));
    }

    #[test]
    fn cpu_temperature_prefers_package_sensor() {
        let readings = vec![
            TemperatureReading { label: "nvme Composite".into(), celsius: 41.0 },
            TemperatureReading { label: "coretemp Core 0".into(), celsius: 36.0 },
            TemperatureReading { label: "coretemp Package id 0".into(), celsius: 38.0 },
        ];
        assert_eq!(cpu_temperature(&readings), Some(38.0));
        assert_eq!(cpu_temperature(&[]), None);
    }

    #[test]
    fn sampler_produces_a_snapshot() {
        let mut sampler = Sampler::new();
        std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
        let snap = sampler.sample();
        assert!(snap.memory.total > 0);
        assert!(snap.host.logical_cores > 0);
        assert!((0.0..=100.0).contains(&snap.cpu.usage));
    }
}
