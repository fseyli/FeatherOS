use std::net::UdpSocket;
use std::time::Duration;

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairResponse {
    pub device_id: i64,
    pub device_name: String,
    pub platform: String,
    pub token: String,
    pub token_prefix: String,
    pub scopes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetrySummary {
    pub hostname: String,
    pub cpu_usage: f32,
    pub cpu_temp: Option<f32>,
    pub mem_used: u64,
    pub mem_total: u64,
    pub rx_bps: u64,
    pub tx_bps: u64,
    pub primary_nic: Option<String>,
    pub link_type: String,
    pub uptime_secs: u64,
    pub disk_used_pct: f32,
    #[serde(default)]
    pub disk_free: u64,
    #[serde(default)]
    pub disk_total: u64,
    #[serde(default)]
    pub load1: f32,
    #[serde(default)]
    pub primary_ip: Option<String>,
    #[serde(default)]
    pub logical_cores: u32,
}

/// Authenticate once via `POST /api/v1/auth/device-token` and return a scoped `fth_...` Bearer token.
pub async fn pair_device(
    client: &reqwest::Client,
    base_url: &str,
    username: &str,
    password: &str,
    totp_code: Option<&str>,
    device_name: &str,
) -> anyhow::Result<PairResponse> {
    let url = format!("{}/api/v1/auth/device-token", base_url.trim_end_matches('/'));
    let resp = client
        .post(&url)
        .timeout(Duration::from_secs(10))
        .json(&json!({
            "username": username.trim(),
            "password": password,
            "totpCode": totp_code.filter(|s| !s.trim().is_empty()),
            "deviceName": device_name.trim(),
            "platform": "windows",
        }))
        .send()
        .await
        .context("could not reach Feather OS server")?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        bail!("Pairing failed ({status}): {text}");
    }
    Ok(resp.json::<PairResponse>().await?)
}

/// Fetch a live telemetry snapshot from `GET /api/v1/telemetry/snapshot`.
pub async fn fetch_telemetry(
    client: &reqwest::Client,
    base_url: &str,
    token: &str,
) -> anyhow::Result<TelemetrySummary> {
    let url = format!("{}/api/v1/telemetry/snapshot", base_url.trim_end_matches('/'));
    let resp = client
        .get(&url)
        .bearer_auth(token)
        .timeout(Duration::from_secs(4))
        .send()
        .await
        .context("telemetry request failed")?;
    if !resp.status().is_success() {
        bail!("telemetry HTTP {}", resp.status());
    }
    let val: serde_json::Value = resp.json().await?;
    let hostname = val["host"]["hostname"].as_str().unwrap_or("Feather").to_owned();
    let uptime_secs = val["host"]["uptimeSecs"].as_u64().unwrap_or(0);
    let cpu_usage = val["cpu"]["usage"].as_f64().unwrap_or(0.0) as f32;
    let cpu_temp = val["cpu"]["temperature"].as_f64().map(|t| t as f32);
    let mem_used = val["memory"]["used"].as_u64().unwrap_or(0);
    let mem_total = val["memory"]["total"].as_u64().unwrap_or(1);
    let rx_bps = val["network"]["rxBps"].as_u64().unwrap_or(0);
    let tx_bps = val["network"]["txBps"].as_u64().unwrap_or(0);
    let primary_nic = val["network"]["primary"].as_str().map(|s| s.to_owned());

    let link_type = primary_nic
        .as_deref()
        .map(|n| {
            let lower = n.to_lowercase();
            if lower.starts_with("wl") || lower.contains("wi-fi") || lower.contains("wifi") {
                "Wi-Fi"
            } else {
                "Ethernet"
            }
        })
        .unwrap_or("Ethernet")
        .to_owned();

    let (disk_tot, disk_avail) = val["disks"]
        .as_array()
        .map(|arr| {
            arr.iter().filter(|d| !d["mountPoint"].as_str().unwrap_or("").starts_with("/boot")).fold((0u64, 0u64), |(t, a), d| {
                (
                    t.saturating_add(d["total"].as_u64().unwrap_or(0)),
                    a.saturating_add(d["available"].as_u64().unwrap_or(0)),
                )
            })
        })
        .unwrap_or((0, 0));
    let disk_used_pct = if disk_tot > 0 {
        ((disk_tot.saturating_sub(disk_avail)) as f64 / disk_tot as f64 * 100.0) as f32
    } else {
        0.0
    };

    let load1 = val["load"][0].as_f64().unwrap_or(0.0) as f32;
    let logical_cores = val["host"]["logicalCores"].as_u64().unwrap_or(0) as u32;
    let primary_ip = val["network"]["interfaces"].as_array().and_then(|ifaces| {
        let primary = primary_nic.as_deref()?;
        let iface = ifaces.iter().find(|i| i["name"].as_str() == Some(primary))?;
        let addrs = iface["addresses"].as_array()?;
        addrs
            .iter()
            .filter_map(|a| a.as_str())
            .find(|a| a.contains('.'))
            .map(|a| a.split('/').next().unwrap_or(a).to_owned())
    });

    Ok(TelemetrySummary {
        disk_free: disk_avail,
        disk_total: disk_tot,
        load1,
        primary_ip,
        logical_cores,
        hostname,
        cpu_usage,
        cpu_temp,
        mem_used,
        mem_total,
        rx_bps,
        tx_bps,
        primary_nic,
        link_type,
        uptime_secs,
        disk_used_pct,
    })
}

/// Fetch overall trust posture from `GET /api/v1/trust/summary`.
pub async fn fetch_trust_summary(
    client: &reqwest::Client,
    base_url: &str,
    token: &str,
) -> anyhow::Result<serde_json::Value> {
    let url = format!("{}/api/v1/trust/summary", base_url.trim_end_matches('/'));
    let resp = client
        .get(&url)
        .bearer_auth(token)
        .timeout(Duration::from_secs(4))
        .send()
        .await?;
    if !resp.status().is_success() {
        bail!("trust summary HTTP {}", resp.status());
    }
    Ok(resp.json().await?)
}

/// Send a standard IEEE Wake-on-LAN magic packet (UDP broadcast port 9) for a MAC address (`AA:BB:CC:DD:EE:FF`).
pub fn send_wol_packet(mac_str: &str) -> anyhow::Result<()> {
    let parts: Vec<&str> = mac_str
        .trim()
        .split([':', '-'])
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() != 6 {
        bail!("MAC address must have 6 hex octets (e.g. AA:BB:CC:DD:EE:FF)");
    }
    let mut mac = [0u8; 6];
    for (i, p) in parts.iter().enumerate() {
        mac[i] = u8::from_str_radix(p, 16).context("invalid hex octet in MAC address")?;
    }
    let mut packet = [0u8; 102];
    packet[..6].fill(0xFF);
    for i in 0..16 {
        packet[6 + i * 6..12 + i * 6].copy_from_slice(&mac);
    }
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket.set_broadcast(true)?;
    socket.send_to(&packet, "255.255.255.255:9")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_wol_mac() {
        assert!(send_wol_packet("not-a-mac").is_err());
        assert!(send_wol_packet("AA:BB:CC").is_err());
    }
}
