use std::time::Duration;

use mdns_sd::{ServiceDaemon, ServiceEvent};
use serde::{Deserialize, Serialize};

pub const FEATHER_MDNS_SERVICE: &str = "_feather._tcp.local.";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredServer {
    pub name: String,
    pub host: String,
    pub ip: String,
    pub port: u16,
    pub url: String,
    pub version: Option<String>,
    pub smb: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedEndpoint {
    pub url: String,
    pub host: String,
    /// `"lan"`, `"vpn"`, or `"offline"`
    pub route_kind: String,
    pub version: Option<String>,
}

/// Browse `_feather._tcp.local.` on the LAN via mDNS for `timeout_ms` milliseconds.
pub async fn discover_lan_servers(timeout_ms: u64) -> Vec<DiscoveredServer> {
    tokio::task::spawn_blocking(move || scan_mdns_blocking(Duration::from_millis(timeout_ms.clamp(300, 4000))))
        .await
        .unwrap_or_default()
}

fn scan_mdns_blocking(timeout: Duration) -> Vec<DiscoveredServer> {
    let Ok(mdns) = ServiceDaemon::new() else {
        return Vec::new();
    };
    let Ok(receiver) = mdns.browse(FEATHER_MDNS_SERVICE) else {
        let _ = mdns.shutdown();
        return Vec::new();
    };

    let deadline = std::time::Instant::now() + timeout;
    let mut found: Vec<DiscoveredServer> = Vec::new();

    while let Some(rem) = deadline.checked_duration_since(std::time::Instant::now()) {
        if rem.is_zero() {
            break;
        }
        match receiver.recv_timeout(rem.min(Duration::from_millis(120))) {
            Ok(ServiceEvent::ServiceResolved(info)) => {
                let ip = info
                    .get_addresses_v4()
                    .into_iter()
                    .next()
                    .map(|a| a.to_string())
                    .or_else(|| info.get_addresses().iter().next().map(|a| a.to_string()));
                let Some(ip) = ip else { continue };
                let port = info.get_port();
                let url = format!("http://{ip}:{port}");
                if found.iter().any(|s| s.url == url) {
                    continue;
                }
                let version = info.get_property_val_str("version").map(|s| s.to_owned());
                let smb = info
                    .get_property_val_str("smb")
                    .map(|s| s.eq_ignore_ascii_case("true"))
                    .unwrap_or(true);
                let clean_name = info
                    .get_fullname()
                    .split('.')
                    .next()
                    .unwrap_or("Feather OS")
                    .to_owned();
                found.push(DiscoveredServer {
                    name: clean_name,
                    host: info.get_hostname().trim_end_matches('.').to_owned(),
                    ip,
                    port,
                    url,
                    version,
                    smb,
                });
            }
            Ok(_) => {}
            Err(_) => {}
        }
    }
    let _ = mdns.stop_browse(FEATHER_MDNS_SERVICE);
    let _ = mdns.shutdown();
    found
}

/// Normalize a user-supplied server host or URL into `http(s)://host:port`.
pub fn normalize_server_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_owned()
    } else if trimmed.contains(':') {
        format!("http://{trimmed}")
    } else {
        format!("http://{trimmed}:8080")
    }
}

/// Extract bare host/IP from a normalized server URL (for SMB `\\<host>\Share`).
pub fn extract_host(url: &str) -> String {
    let no_scheme = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    let host_port = no_scheme.split('/').next().unwrap_or(no_scheme);
    host_port.split(':').next().unwrap_or(host_port).to_owned()
}

/// Probe `/api/v1/health` with a short timeout; returns version string if reachable.
pub async fn probe_health(client: &reqwest::Client, base_url: &str) -> Option<String> {
    let url = format!("{}/api/v1/health", base_url.trim_end_matches('/'));
    let resp = client
        .get(&url)
        .timeout(Duration::from_millis(1200))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: serde_json::Value = resp.json().await.ok()?;
    if body.get("status").and_then(|v| v.as_str()) == Some("ok") {
        Some(body.get("version").and_then(|v| v.as_str()).unwrap_or("0.1.0").to_owned())
    } else {
        None
    }
}

/// Resolve the best active server URL: prefer LAN (`<1.2s` health check), then fallback to Tailscale/WireGuard VPN URL.
pub async fn resolve_active_endpoint(
    client: &reqwest::Client,
    lan_url: Option<&str>,
    vpn_url: Option<&str>,
) -> ResolvedEndpoint {
    if let Some(lan) = lan_url.filter(|s| !s.trim().is_empty()) {
        let norm = normalize_server_url(lan);
        if let Some(ver) = probe_health(client, &norm).await {
            return ResolvedEndpoint {
                host: extract_host(&norm),
                url: norm,
                route_kind: "lan".into(),
                version: Some(ver),
            };
        }
    }
    if let Some(vpn) = vpn_url.filter(|s| !s.trim().is_empty()) {
        let norm = normalize_server_url(vpn);
        if let Some(ver) = probe_health(client, &norm).await {
            return ResolvedEndpoint {
                host: extract_host(&norm),
                url: norm,
                route_kind: "vpn".into(),
                version: Some(ver),
            };
        }
    }
    let fallback = lan_url
        .or(vpn_url)
        .map(normalize_server_url)
        .unwrap_or_default();
    ResolvedEndpoint {
        host: extract_host(&fallback),
        url: fallback,
        route_kind: "offline".into(),
        version: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_urls_and_extracts_hosts() {
        assert_eq!(normalize_server_url("192.168.1.50"), "http://192.168.1.50:8080");
        assert_eq!(normalize_server_url("feather.ts.net:8443/"), "http://feather.ts.net:8443");
        assert_eq!(normalize_server_url("https://nas.example.com/"), "https://nas.example.com");
        assert_eq!(extract_host("http://192.168.1.50:8080"), "192.168.1.50");
        assert_eq!(extract_host("https://feather.ts.net:8443/api"), "feather.ts.net");
    }
}
