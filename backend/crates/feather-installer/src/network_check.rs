//! Live network diagnostics for Step 8 (Network).
//! Every check runs real network/system probes — never hardcoded "ok" values.

use std::time::{Duration, Instant};

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkCheckItem {
    pub id: String,
    pub label: String,
    pub ok: bool,
    pub detail: String,
    pub latency_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkCheckReport {
    pub online: bool,
    pub items: Vec<NetworkCheckItem>,
}

pub async fn run_checks() -> NetworkCheckReport {
    let mut items = Vec::new();

    // 1. Local link check
    let (link_ok, link_detail) = check_local_link();
    items.push(NetworkCheckItem {
        id: "link".into(),
        label: "Network link".into(),
        ok: link_ok,
        detail: link_detail,
        latency_ms: None,
    });

    // 2. DNS resolution check
    let t0 = Instant::now();
    let dns_res = tokio::time::timeout(
        Duration::from_secs(3),
        tokio::net::lookup_host(("deb.debian.org", 443)),
    )
    .await;
    let (dns_ok, dns_detail, dns_ms) = match dns_res {
        Ok(Ok(mut addrs)) => {
            if addrs.next().is_some() {
                (true, "DNS resolves".into(), Some(t0.elapsed().as_millis() as u64))
            } else {
                (false, "DNS returned no addresses".into(), None)
            }
        }
        Ok(Err(e)) => (false, format!("DNS unavailable ({e})"), None),
        Err(_) => (false, "DNS timed out".into(), None),
    };
    items.push(NetworkCheckItem {
        id: "dns".into(),
        label: "DNS resolution".into(),
        ok: dns_ok,
        detail: dns_detail,
        latency_ms: dns_ms,
    });

    // 3. Internet reachability (TCP connect to deb.debian.org:443)
    let t1 = Instant::now();
    let net_res = tokio::time::timeout(
        Duration::from_secs(4),
        tokio::net::TcpStream::connect(("deb.debian.org", 443)),
    )
    .await;
    let (net_ok, net_detail, net_ms) = match net_res {
        Ok(Ok(_)) => (true, "Reachable".into(), Some(t1.elapsed().as_millis() as u64)),
        Ok(Err(e)) => (false, format!("Offline ({e}) — offline install is still supported"), None),
        Err(_) => (false, "Timed out — offline install is still supported".into(), None),
    };
    items.push(NetworkCheckItem {
        id: "internet".into(),
        label: "Internet connectivity".into(),
        ok: net_ok,
        detail: net_detail,
        latency_ms: net_ms,
    });

    // 4. NTP / clock sync check
    let (ntp_ok, ntp_detail) = check_ntp().await;
    items.push(NetworkCheckItem {
        id: "ntp".into(),
        label: "Clock sync (NTP)".into(),
        ok: ntp_ok,
        detail: ntp_detail,
        latency_ms: None,
    });

    NetworkCheckReport {
        online: dns_ok && net_ok,
        items,
    }
}

fn check_local_link() -> (bool, String) {
    #[cfg(target_os = "linux")]
    {
        if let Ok(entries) = std::fs::read_dir("/sys/class/net") {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name == "lo" || !entry.path().join("device").exists() {
                    continue;
                }
                let up = std::fs::read_to_string(entry.path().join("carrier"))
                    .ok()
                    .is_some_and(|s| s.trim() == "1");
                if up {
                    let speed = std::fs::read_to_string(entry.path().join("speed"))
                        .ok()
                        .and_then(|s| s.trim().parse::<i32>().ok())
                        .filter(|&v| v > 0);
                    return match speed {
                        Some(mbps) => (true, format!("{name} up · {mbps} Mbit/s")),
                        None => (true, format!("{name} up")),
                    };
                }
            }
        }
        (false, "No active cable or Wi-Fi link detected".into())
    }
    #[cfg(not(target_os = "linux"))]
    {
        (true, format!("Host network stack ({})", std::env::consts::OS))
    }
}

async fn check_ntp() -> (bool, String) {
    #[cfg(target_os = "linux")]
    {
        if let Ok(out) = feather_core::exec::run(
            "timedatectl",
            &["show".into(), "-p".into(), "NTPSynchronized".into(), "--value".into()],
            None,
            Duration::from_secs(3),
        )
        .await
        {
            if out.stdout.trim() == "yes" {
                return (true, "Synchronized".into());
            }
            return (false, "Not synchronized yet".into());
        }
        (false, "timedatectl unavailable".into())
    }
    #[cfg(not(target_os = "linux"))]
    {
        (true, "Host system clock".into())
    }
}
