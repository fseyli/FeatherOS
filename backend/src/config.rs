//! Daemon configuration, loaded from `/etc/featheros/config.toml`.
//!
//! The path can be overridden with `--config <path>` or the `FEATHER_CONFIG`
//! environment variable. Every key is optional; missing keys fall back to the
//! defaults below, so an empty or absent file is a valid configuration.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
};

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};

pub const DEFAULT_CONFIG_PATH: &str = "/etc/featheros/config.toml";

/// Ports the management UI must never take, so hosted websites and reverse
/// proxies on the server always keep them.
const RESERVED_PORTS: [u16; 2] = [80, 443];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Plain HTTP listener for the web desktop and API.
    pub http_bind: SocketAddr,
    /// HTTPS listener. Set to `false`/omit via `https_enabled = false` to disable.
    pub https_bind: SocketAddr,
    pub https_enabled: bool,
    /// State directory: SQLite database, JWT secret, generated TLS material.
    pub data_dir: PathBuf,
    /// How often the telemetry sampler refreshes, in milliseconds.
    pub telemetry_interval_ms: u64,
    /// Name shown for this server in the apps (defaults to the machine's hostname).
    pub server_name: Option<String>,
    /// Lifetime of a browser session before the user must sign in again.
    pub session_ttl_hours: i64,
    /// Mark the session cookie `Secure`. Enable when the UI is only reached over HTTPS.
    pub cookie_secure: bool,
    /// Per-app persistent data, ZimaOS/CasaOS compatible (`/DATA/AppData/<app>`).
    pub apps_data_dir: PathBuf,
    /// Shared media library mounted into media apps.
    pub media_dir: PathBuf,
    /// Caddy's admin API, used to publish reverse proxy routes.
    pub caddy_admin_url: String,
    /// Root of the web file manager. Users cannot browse above it.
    pub files_root: PathBuf,
    /// User and group IDs handed to app containers as `PUID`/`PGID`.
    pub puid: u32,
    pub pgid: u32,
    /// Time zone handed to app containers as `TZ`. Detected from the host when unset.
    pub timezone: Option<String>,
    /// GeoNames gazetteer (cities1000.txt, admin1CodesASCII.txt,
    /// countryInfo.txt) for offline photo place names. Optional.
    pub geonames_dir: PathBuf,
    pub tls: TlsConfig,
    pub agent: AgentConfig,
}

/// How privileged operations are performed.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AgentConfig {
    /// `socket`: send them to feather-agent (production). `embedded`: run them
    /// in this process with the same policy (development, or a daemon that
    /// runs as root without the agent). `auto`: socket if it exists, else
    /// embedded.
    pub mode: String,
    pub socket: PathBuf,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self { mode: "auto".into(), socket: PathBuf::from(feather_core::DEFAULT_SOCKET) }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TlsConfig {
    /// PEM certificate chain. When unset, a self-signed certificate is generated
    /// in `<data_dir>/tls/` on first start.
    pub cert_path: Option<PathBuf>,
    /// PEM private key matching `cert_path`.
    pub key_path: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            http_bind: SocketAddr::from(([0, 0, 0, 0], 8080)),
            https_bind: SocketAddr::from(([0, 0, 0, 0], 8443)),
            https_enabled: true,
            data_dir: default_data_dir(),
            telemetry_interval_ms: 1500,
            session_ttl_hours: 24 * 7,
            server_name: None,
            cookie_secure: false,
            apps_data_dir: PathBuf::from("/DATA/AppData"),
            media_dir: PathBuf::from("/DATA/Media"),
            files_root: PathBuf::from("/DATA"),
            caddy_admin_url: "http://127.0.0.1:2019".into(),
            puid: 1000,
            pgid: 1000,
            timezone: None,
            geonames_dir: PathBuf::from("/usr/share/feather/geonames"),
            tls: TlsConfig::default(),
            agent: AgentConfig::default(),
        }
    }
}

fn default_data_dir() -> PathBuf {
    if cfg!(unix) {
        PathBuf::from("/var/lib/featheros")
    } else {
        // Development on non-Linux hosts keeps state next to the binary's cwd.
        PathBuf::from("feather-data")
    }
}

impl Config {
    /// Resolve the config path from CLI/env and load it.
    pub fn load() -> anyhow::Result<(Self, PathBuf)> {
        let path = config_path_from_args()
            .or_else(|| std::env::var_os("FEATHER_CONFIG").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from(DEFAULT_CONFIG_PATH));
        let cfg = Self::load_from(&path)?;
        Ok((cfg, path))
    }

    pub fn load_from(path: &Path) -> anyhow::Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text)
                .with_context(|| format!("invalid configuration in {}", path.display())),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                tracing::warn!(path = %path.display(), "config file not found, using defaults");
                Ok(Self::default())
            }
            Err(err) => Err(err).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        for (label, addr) in [("http_bind", self.http_bind), ("https_bind", self.https_bind)] {
            if RESERVED_PORTS.contains(&addr.port()) {
                bail!(
                    "{label} uses port {}; ports 80 and 443 are reserved for hosted websites and reverse proxies",
                    addr.port()
                );
            }
        }
        if self.https_enabled && self.http_bind.port() == self.https_bind.port() {
            bail!("http_bind and https_bind must use different ports");
        }
        if self.tls.cert_path.is_some() != self.tls.key_path.is_some() {
            bail!("tls.cert_path and tls.key_path must be set together");
        }
        if !(250..=60_000).contains(&self.telemetry_interval_ms) {
            bail!("telemetry_interval_ms must be between 250 and 60000");
        }
        if !(1..=24 * 90).contains(&self.session_ttl_hours) {
            bail!("session_ttl_hours must be between 1 and 2160");
        }
        if !matches!(self.agent.mode.as_str(), "auto" | "embedded" | "socket") {
            bail!("agent.mode must be auto, embedded or socket");
        }
        Ok(())
    }

    /// Build the client for privileged operations according to `agent.mode`.
    pub fn agent_client(&self) -> feather_core::client::AgentClient {
        use feather_core::{client::AgentClient, ops::Context};
        let embedded = || AgentClient::Embedded(Context::host(self.files_root.clone(), self.data_dir.join("agent")));
        match self.agent.mode.as_str() {
            "socket" => AgentClient::Socket(self.agent.socket.clone()),
            "embedded" => embedded(),
            _ if cfg!(unix) && self.agent.socket.exists() => AgentClient::Socket(self.agent.socket.clone()),
            _ => embedded(),
        }
    }

    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("feather.db")
    }

    /// Compose projects created by Feather: `<data_dir>/stacks/<name>/docker-compose.yml`.
    pub fn stacks_dir(&self) -> PathBuf {
        self.data_dir.join("stacks")
    }

    /// Extracted App Store catalogs.
    pub fn store_dir(&self) -> PathBuf {
        self.data_dir.join("store")
    }

    /// Ports the daemon itself listens on, which apps must not publish.
    pub fn own_ports(&self) -> Vec<u16> {
        let mut ports = vec![self.http_bind.port()];
        if self.https_enabled {
            ports.push(self.https_bind.port());
        }
        ports
    }

    /// Configured time zone, else the host's (`/etc/timezone`, `TZ`), else UTC.
    pub fn effective_timezone(&self) -> String {
        if let Some(tz) = self.timezone.as_deref().filter(|tz| !tz.is_empty()) {
            return tz.to_owned();
        }
        if let Ok(text) = std::fs::read_to_string("/etc/timezone") {
            let tz = text.trim();
            if !tz.is_empty() {
                return tz.to_owned();
            }
        }
        if let Ok(target) = std::fs::read_link("/etc/localtime") {
            let path = target.to_string_lossy();
            if let Some(idx) = path.find("zoneinfo/") {
                return path[idx + "zoneinfo/".len()..].to_owned();
            }
        }
        std::env::var("TZ").ok().filter(|tz| !tz.is_empty()).unwrap_or_else(|| "UTC".into())
    }
}

fn config_path_from_args() -> Option<PathBuf> {
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--config" || arg == "-c" {
            return args.next().map(PathBuf::from);
        }
        if let Some(rest) = arg.to_str().and_then(|a| a.strip_prefix("--config=")) {
            return Some(PathBuf::from(rest));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_gives_defaults() {
        let cfg: Config = toml::from_str("").unwrap();
        assert_eq!(cfg.http_bind.port(), 8080);
        assert_eq!(cfg.https_bind.port(), 8443);
        cfg.validate().unwrap();
    }

    #[test]
    fn reserved_ports_are_rejected() {
        let cfg: Config = toml::from_str("http_bind = \"0.0.0.0:80\"").unwrap();
        assert!(cfg.validate().is_err());
        let cfg: Config = toml::from_str("https_bind = \"0.0.0.0:443\"").unwrap();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn unknown_keys_are_rejected() {
        assert!(toml::from_str::<Config>("http_port = 9000").is_err());
    }
}
