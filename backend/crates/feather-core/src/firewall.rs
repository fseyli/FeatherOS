//! Structured `nftables` default-deny firewall rendering, validation, apply
//! with backup/restore rollback, and `ss` listening-socket exposure inspection.

use std::{
    net::IpAddr,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};

use crate::{CoreError, exec};

pub const NFT_CONF_PATH: &str = "/etc/nftables.d/feather.nft";
const BACKUP_FILE: &str = "firewall.nft.bak";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FirewallRule {
    #[serde(default)]
    pub id: i64,
    pub port: u16,
    /// `"tcp"` or `"udp"`.
    pub proto: String,
    /// `"any"`, `"lan"`, or an IPv4/IPv6 address or CIDR (e.g. `192.168.1.0/24`).
    pub source: String,
    /// `"accept"` or `"drop"`.
    pub action: String,
    #[serde(default)]
    pub comment: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FirewallConfig {
    pub enabled: bool,
    /// `"drop"` (recommended default-deny) or `"accept"`.
    pub default_inbound: String,
    pub allow_ssh: bool,
    pub allow_shares_lan: bool,
    pub allow_vpn: bool,
    pub rules: Vec<FirewallRule>,
}

impl Default for FirewallConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            default_inbound: "drop".into(),
            allow_ssh: true,
            allow_shares_lan: true,
            allow_vpn: true,
            rules: Vec::new(),
        }
    }
}

pub fn validate_source(src: &str) -> Result<(), CoreError> {
    let s = src.trim();
    if matches!(s, "any" | "lan") {
        return Ok(());
    }
    if let Some((ip_str, prefix_str)) = s.split_once('/') {
        let ip: IpAddr = ip_str
            .parse()
            .map_err(|_| CoreError::bad(format!("invalid CIDR address `{s}`")))?;
        let prefix: u8 = prefix_str
            .parse()
            .map_err(|_| CoreError::bad(format!("invalid CIDR prefix in `{s}`")))?;
        let max = if ip.is_ipv4() { 32 } else { 128 };
        if prefix == 0 || prefix > max {
            return Err(CoreError::bad(format!("CIDR prefix out of range in `{s}`")));
        }
        return Ok(());
    }
    s.parse::<IpAddr>()
        .map(|_| ())
        .map_err(|_| CoreError::bad(format!("source must be `any`, `lan`, or an IP/CIDR (`{s}`)")))
}

pub fn validate_config(cfg: &FirewallConfig) -> Result<(), CoreError> {
    if !matches!(cfg.default_inbound.as_str(), "drop" | "accept") {
        return Err(CoreError::bad("default_inbound must be `drop` or `accept`"));
    }
    if cfg.rules.len() > 256 {
        return Err(CoreError::bad("maximum of 256 custom firewall rules supported"));
    }
    for r in &cfg.rules {
        if r.port == 0 {
            return Err(CoreError::bad("port must be between 1 and 65535"));
        }
        if !matches!(r.proto.as_str(), "tcp" | "udp") {
            return Err(CoreError::bad(format!("protocol must be `tcp` or `udp`, got `{}`", r.proto)));
        }
        if !matches!(r.action.as_str(), "accept" | "drop") {
            return Err(CoreError::bad(format!("action must be `accept` or `drop`, got `{}`", r.action)));
        }
        // Prevent locking out Feather management UI on 8080/8443.
        if r.enabled && r.action == "drop" && r.proto == "tcp" && matches!(r.port, 8080 | 8443) {
            return Err(CoreError::bad(
                "cannot add a drop rule on Feather OS management ports 8080/8443",
            ));
        }
        validate_source(&r.source)?;
        if r.comment.len() > 80
            || r.comment.chars().any(|c| c.is_control() || matches!(c, '"' | '\\' | ';' | '{' | '}'))
        {
            return Err(CoreError::bad("rule comment contains disallowed characters"));
        }
    }
    Ok(())
}

/// Render an atomic nftables script (`table inet feather_guard`).
/// Always permits loopback, established/related traffic, ICMP, and Feather UI (8080/8443).
pub fn render_nftables(cfg: &FirewallConfig) -> Result<String, CoreError> {
    validate_config(cfg)?;
    if !cfg.enabled {
        return Ok(
            "# Managed by Feather OS — firewall disabled\n\
             table inet feather_guard\n\
             delete table inet feather_guard\n"
                .into(),
        );
    }

    let policy = cfg.default_inbound.as_str();
    let mut out = String::new();
    out.push_str("# Managed by Feather OS — do not edit manually\n");
    out.push_str("table inet feather_guard\n");
    out.push_str("delete table inet feather_guard\n\n");
    out.push_str("table inet feather_guard {\n");
    out.push_str("    set lan_v4 {\n");
    out.push_str("        type ipv4_addr; flags interval;\n");
    out.push_str("        elements = { 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, 100.64.0.0/10 }\n");
    out.push_str("    }\n");
    out.push_str("    set lan_v6 {\n");
    out.push_str("        type ipv6_addr; flags interval;\n");
    out.push_str("        elements = { fc00::/7, fe80::/10 }\n");
    out.push_str("    }\n\n");
    out.push_str("    chain input {\n");
    out.push_str(&format!("        type filter hook input priority 0; policy {policy};\n"));
    out.push_str("        iifname \"lo\" accept\n");
    out.push_str("        ct state established,related accept\n");
    out.push_str("        ct state invalid drop\n");
    out.push_str("        ip protocol icmp accept\n");
    out.push_str("        ip6 nexthdr icmpv6 accept\n");
    out.push_str("        # Feather OS management ports are always preserved to prevent lockout\n");
    out.push_str("        tcp dport { 8080, 8443 } accept\n");
    out.push_str("        # mDNS discovery on LAN\n");
    out.push_str("        ip saddr @lan_v4 udp dport 5353 accept\n");

    if cfg.allow_ssh {
        out.push_str("        tcp dport 22 accept\n");
    }
    if cfg.allow_shares_lan {
        out.push_str("        ip saddr @lan_v4 tcp dport { 445, 2049, 111 } accept\n");
        out.push_str("        ip6 saddr @lan_v6 tcp dport { 445, 2049, 111 } accept\n");
    }
    if cfg.allow_vpn {
        out.push_str("        iifname \"tailscale0\" accept\n");
        out.push_str("        iifname \"wg*\" accept\n");
        out.push_str("        udp dport { 41641, 51820 } accept\n");
    }

    for r in &cfg.rules {
        if !r.enabled {
            continue;
        }
        let comment = if r.comment.is_empty() {
            String::new()
        } else {
            format!(" comment \"{}\"", r.comment)
        };
        let s = r.source.trim();
        if s == "any" {
            out.push_str(&format!("        {} dport {} {}{}\n", r.proto, r.port, r.action, comment));
        } else if s == "lan" {
            out.push_str(&format!(
                "        ip saddr @lan_v4 {} dport {} {}{}\n",
                r.proto, r.port, r.action, comment
            ));
            out.push_str(&format!(
                "        ip6 saddr @lan_v6 {} dport {} {}{}\n",
                r.proto, r.port, r.action, comment
            ));
        } else if s.contains(':') {
            out.push_str(&format!(
                "        ip6 saddr {} {} dport {} {}{}\n",
                s, r.proto, r.port, r.action, comment
            ));
        } else {
            out.push_str(&format!(
                "        ip saddr {} {} dport {} {}{}\n",
                s, r.proto, r.port, r.action, comment
            ));
        }
    }

    out.push_str("    }\n}\n");
    Ok(out)
}

fn backup_path(state_dir: &Path) -> PathBuf {
    state_dir.join(BACKUP_FILE)
}

/// Validate with `nft -c -f`, back up previous rules, and apply atomically.
pub async fn apply(state_dir: &Path, cfg: &FirewallConfig) -> Result<(), CoreError> {
    let rendered = render_nftables(cfg)?;
    if cfg!(not(target_os = "linux")) {
        return Err(CoreError::unavailable("nftables firewall requires Linux"));
    }

    tokio::fs::create_dir_all(state_dir)
        .await
        .map_err(|e| CoreError::internal(format!("create state dir: {e}")))?;
    let conf = Path::new(NFT_CONF_PATH);
    if let Some(parent) = conf.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| CoreError::internal(format!("create nftables dir: {e}")))?;
    }

    let bak = backup_path(state_dir);
    if !bak.exists() {
        let prev = tokio::fs::read_to_string(conf).await.unwrap_or_default();
        tokio::fs::write(&bak, prev)
            .await
            .map_err(|e| CoreError::internal(format!("write firewall backup: {e}")))?;
    }

    let tmp = state_dir.join("feather.nft.candidate");
    tokio::fs::write(&tmp, &rendered)
        .await
        .map_err(|e| CoreError::internal(format!("write candidate nft: {e}")))?;

    let check = exec::run("nft", &["-c".into(), "-f".into(), tmp.display().to_string()], None, Duration::from_secs(10)).await?;
    if check.code != 0 {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(CoreError::bad(format!("nftables validation failed: {}", check.stderr.trim())));
    }

    tokio::fs::write(conf, &rendered)
        .await
        .map_err(|e| CoreError::internal(format!("write {}: {e}", conf.display())))?;
    let _ = tokio::fs::remove_file(&tmp).await;

    let run = exec::run("nft", &["-f".into(), NFT_CONF_PATH.into()], None, Duration::from_secs(10)).await?;
    if run.code != 0 {
        let _ = restore(state_dir).await;
        return Err(CoreError::internal(format!("nft apply failed (rolled back): {}", run.stderr.trim())));
    }
    Ok(())
}

pub async fn restore(state_dir: &Path) -> Result<(), CoreError> {
    if cfg!(not(target_os = "linux")) {
        return Ok(());
    }
    let bak = backup_path(state_dir);
    let prev = tokio::fs::read_to_string(&bak).await.unwrap_or_default();
    if prev.trim().is_empty() {
        let _ = tokio::fs::remove_file(NFT_CONF_PATH).await;
        let _ = exec::run("nft", &["delete".into(), "table".into(), "inet".into(), "feather_guard".into()], None, Duration::from_secs(10)).await;
    } else {
        let _ = tokio::fs::write(NFT_CONF_PATH, &prev).await;
        let _ = exec::run("nft", &["-f".into(), NFT_CONF_PATH.into()], None, Duration::from_secs(10)).await;
    }
    let _ = tokio::fs::remove_file(&bak).await;
    Ok(())
}

pub async fn commit(state_dir: &Path) -> Result<(), CoreError> {
    let bak = backup_path(state_dir);
    if bak.exists() {
        let _ = tokio::fs::remove_file(&bak).await;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Exposure monitor (`ss -ltnupH`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ListeningSocket {
    pub proto: String,
    pub bind_addr: String,
    pub port: u16,
    pub process: Option<String>,
    /// True when bound to `0.0.0.0`, `::`, or `*` (reachable from other hosts).
    pub binds_all: bool,
}

pub async fn list_listening_sockets() -> Result<Vec<ListeningSocket>, CoreError> {
    if cfg!(not(target_os = "linux")) {
        return Err(CoreError::unavailable("listening-socket inspection (`ss`) requires Linux"));
    }
    let out = exec::run("ss", &["-ltnupH".into()], None, Duration::from_secs(8)).await?;
    if out.code != 0 {
        return Err(CoreError::internal(format!("ss failed: {}", out.stderr.trim())));
    }
    Ok(parse_ss_listening(&out.stdout))
}

/// Parse `ss -ltnupH` lines into structured listening sockets.
pub fn parse_ss_listening(stdout: &str) -> Vec<ListeningSocket> {
    let mut sockets = Vec::new();
    for line in stdout.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 5 {
            continue;
        }
        let proto = cols[0].to_ascii_lowercase();
        if !matches!(proto.as_str(), "tcp" | "udp") {
            continue;
        }
        let local = cols[4];
        let Some((addr, port_str)) = local.rsplit_once(':') else {
            continue;
        };
        let Ok(port) = port_str.parse::<u16>() else {
            continue;
        };
        let clean_addr = addr.trim_start_matches('[').trim_end_matches(']').to_owned();
        let binds_all = matches!(clean_addr.as_str(), "0.0.0.0" | "::" | "*");
        let process = cols.get(6).and_then(|u| extract_ss_process(u));
        sockets.push(ListeningSocket {
            proto,
            bind_addr: clean_addr,
            port,
            process,
            binds_all,
        });
    }
    sockets.sort_by_key(|s| (s.port, s.proto.clone(), s.bind_addr.clone()));
    sockets.dedup();
    sockets
}

fn extract_ss_process(field: &str) -> Option<String> {
    let start = field.find('"')? + 1;
    let rest = &field[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_default_deny_and_protects_management_ports() {
        let cfg = FirewallConfig {
            enabled: true,
            default_inbound: "drop".into(),
            allow_ssh: true,
            allow_shares_lan: true,
            allow_vpn: true,
            rules: vec![FirewallRule {
                id: 1,
                port: 8096,
                proto: "tcp".into(),
                source: "lan".into(),
                action: "accept".into(),
                comment: "Jellyfin".into(),
                enabled: true,
            }],
        };
        let nft = render_nftables(&cfg).unwrap();
        assert!(nft.contains("policy drop;"));
        assert!(nft.contains("tcp dport { 8080, 8443 } accept"));
        assert!(nft.contains("ip saddr @lan_v4 tcp dport 8096 accept comment \"Jellyfin\""));
    }

    #[test]
    fn refuses_lockout_and_injection() {
        let mut cfg = FirewallConfig { enabled: true, ..Default::default() };
        cfg.rules.push(FirewallRule {
            id: 1,
            port: 8080,
            proto: "tcp".into(),
            source: "any".into(),
            action: "drop".into(),
            comment: "bad".into(),
            enabled: true,
        });
        assert!(validate_config(&cfg).is_err());

        cfg.rules[0].port = 9000;
        cfg.rules[0].action = "accept".into();
        cfg.rules[0].comment = "x\"; flush ruleset; #".into();
        assert!(validate_config(&cfg).is_err());
    }

    #[test]
    fn parses_ss_listening_output() {
        let sample = "\
tcp   LISTEN 0 4096 0.0.0.0:8080 0.0.0.0:* users:((\"feather-daemon\",pid=412,fd=8))
tcp   LISTEN 0 4096 127.0.0.1:2019 0.0.0.0:* users:((\"caddy\",pid=301,fd=5))
udp   UNCONN 0 0    [::]:51820 [::]:*
";
        let list = parse_ss_listening(sample);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].port, 2019);
        assert!(!list[0].binds_all);
        assert_eq!(list[0].process.as_deref(), Some("caddy"));
        assert_eq!(list[1].port, 8080);
        assert!(list[1].binds_all);
        assert_eq!(list[2].port, 51820);
        assert_eq!(list[2].proto, "udp");
    }
}
