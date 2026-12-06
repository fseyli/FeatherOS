//! systemd-networkd units written by Feather, with backup and restore so a
//! wrong address can be rolled back.

use std::{
    net::{IpAddr, Ipv4Addr},
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};

use crate::{CoreError, exec, names::valid_iface};

pub const NETWORKD_DIR: &str = "/etc/systemd/network";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InterfaceConfig {
    /// dhcp or static.
    pub mode: String,
    /// CIDR, e.g. 192.168.1.20/24 (static only).
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub gateway: Option<String>,
    #[serde(default)]
    pub dns: Vec<String>,
}

pub fn file_for(iface: &str) -> PathBuf {
    PathBuf::from(NETWORKD_DIR).join(format!("10-feather-{iface}.network"))
}

fn parse_cidr(text: &str) -> Option<(Ipv4Addr, u8)> {
    let (ip, prefix) = text.trim().split_once('/')?;
    let ip: Ipv4Addr = ip.parse().ok()?;
    let prefix: u8 = prefix.parse().ok()?;
    ((1..=32).contains(&prefix) && !ip.is_unspecified() && !ip.is_broadcast()).then_some((ip, prefix))
}

fn same_subnet(a: Ipv4Addr, b: Ipv4Addr, prefix: u8) -> bool {
    let mask = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix) };
    u32::from(a) & mask == u32::from(b) & mask
}

pub fn validate_config(cfg: &InterfaceConfig) -> Result<(), String> {
    for dns in &cfg.dns {
        dns.trim().parse::<IpAddr>().map_err(|_| format!("`{dns}` is not an IP address"))?;
    }
    match cfg.mode.as_str() {
        "dhcp" => Ok(()),
        "static" => {
            let (ip, prefix) = cfg
                .address
                .as_deref()
                .and_then(parse_cidr)
                .ok_or("enter the address as IP/prefix, e.g. 192.168.1.20/24")?;
            if let Some(gw) = cfg.gateway.as_deref().filter(|g| !g.trim().is_empty()) {
                let gw: Ipv4Addr = gw.trim().parse().map_err(|_| "the gateway is not an IPv4 address")?;
                if !same_subnet(ip, gw, prefix) {
                    return Err("the gateway must be in the same network as the address".into());
                }
                if gw == ip {
                    return Err("the gateway cannot be the server's own address".into());
                }
            }
            Ok(())
        }
        _ => Err("mode must be dhcp or static".into()),
    }
}

pub fn render(iface: &str, cfg: &InterfaceConfig) -> String {
    let mut out = format!("# Managed by Feather OS.\n[Match]\nName={iface}\n\n[Network]\n");
    if cfg.mode == "dhcp" {
        out.push_str("DHCP=yes\n");
    } else {
        if let Some(a) = &cfg.address {
            out.push_str(&format!("Address={}\n", a.trim()));
        }
        if let Some(g) = cfg.gateway.as_deref().map(str::trim).filter(|g| !g.is_empty()) {
            out.push_str(&format!("Gateway={g}\n"));
        }
    }
    for d in &cfg.dns {
        out.push_str(&format!("DNS={}\n", d.trim()));
    }
    out
}

pub fn parse(text: &str) -> Option<InterfaceConfig> {
    let mut cfg = InterfaceConfig { mode: "dhcp".into(), address: None, gateway: None, dns: vec![] };
    let mut dhcp = false;
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim().to_owned();
        match key.trim() {
            "DHCP" => dhcp = matches!(value.as_str(), "yes" | "ipv4" | "true"),
            "Address" => cfg.address = Some(value),
            "Gateway" => cfg.gateway = Some(value),
            "DNS" => cfg.dns.push(value),
            _ => {}
        }
    }
    cfg.mode = if dhcp || cfg.address.is_none() { "dhcp" } else { "static" }.into();
    Some(cfg)
}

/// Backups live here until a change is committed or restored.
fn backup_for(state_dir: &Path, iface: &str) -> PathBuf {
    state_dir.join(format!("networkd-{iface}.backup"))
}
/// Marks "there was no file before".
const NO_FILE: &str = "\u{0}feather:none";

async fn reload(iface: &str) -> Result<(), CoreError> {
    let short = Duration::from_secs(15);
    for args in [vec!["reload".to_string()], vec!["reconfigure".to_string(), iface.to_string()]] {
        let out = exec::run("networkctl", &args, None, short).await?;
        if !out.success() {
            return Err(CoreError::bad(format!("networkctl: {}", out.error_text())));
        }
    }
    Ok(())
}

pub async fn apply(state_dir: &Path, iface: &str, cfg: &InterfaceConfig) -> Result<(), CoreError> {
    if !valid_iface(iface) {
        return Err(CoreError::bad("invalid interface name"));
    }
    validate_config(cfg).map_err(CoreError::bad)?;
    let path = file_for(iface);
    let backup = backup_for(state_dir, iface);
    if backup.exists() {
        return Err(CoreError::conflict("confirm or wait for the previous network change first"));
    }
    tokio::fs::create_dir_all(state_dir).await?;
    let previous = tokio::fs::read_to_string(&path).await.unwrap_or_else(|_| NO_FILE.into());
    tokio::fs::write(&backup, &previous).await?;
    tokio::fs::create_dir_all(NETWORKD_DIR).await?;
    tokio::fs::write(&path, render(iface, cfg)).await?;
    if let Err(err) = reload(iface).await {
        restore(state_dir, iface).await.ok();
        return Err(err);
    }
    Ok(())
}

pub async fn restore(state_dir: &Path, iface: &str) -> Result<(), CoreError> {
    if !valid_iface(iface) {
        return Err(CoreError::bad("invalid interface name"));
    }
    let backup = backup_for(state_dir, iface);
    let previous = tokio::fs::read_to_string(&backup).await.map_err(|_| CoreError::not_found("no pending change"))?;
    let path = file_for(iface);
    if previous == NO_FILE {
        let _ = tokio::fs::remove_file(&path).await;
    } else {
        tokio::fs::write(&path, previous).await?;
    }
    tokio::fs::remove_file(&backup).await?;
    reload(iface).await
}

pub async fn commit(state_dir: &Path, iface: &str) -> Result<(), CoreError> {
    if !valid_iface(iface) {
        return Err(CoreError::bad("invalid interface name"));
    }
    let _ = tokio::fs::remove_file(backup_for(state_dir, iface)).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let cfg = InterfaceConfig {
            mode: "static".into(),
            address: Some("192.168.1.20/24".into()),
            gateway: Some("192.168.1.1".into()),
            dns: vec!["1.1.1.1".into()],
        };
        assert!(validate_config(&cfg).is_ok());
        assert_eq!(parse(&render("eth0", &cfg)), Some(cfg));
    }

    #[test]
    fn injection_is_refused() {
        let cfg = InterfaceConfig { mode: "dhcp".into(), address: None, gateway: None, dns: vec!["1.1.1.1\n[Route]".into()] };
        assert!(validate_config(&cfg).is_err());
        let cfg = InterfaceConfig { mode: "static".into(), address: Some("10.0.0.2/8\nX=1".into()), gateway: None, dns: vec![] };
        assert!(validate_config(&cfg).is_err());
    }
}
