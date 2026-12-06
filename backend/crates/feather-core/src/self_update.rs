//! Cloud & package self-updater for Feather OS (`feather-daemon` + embedded Web UI,
//! `feather-agent`, and `feather` CLI).
//!
//! Designed for zero-reinstall, zero-data-loss live updates on standard Debian/Linux
//! installs as well as image installs:
//! - Downloads and verifies SHA-256 checksums before touching installed binaries.
//! - Pre-flight validates ELF header, CPU architecture, and `--version` execution.
//! - Backs up the running binaries to `/var/lib/featheros/updates/rollback/`.
//! - Atomically swaps `/usr/local/bin/{feather-daemon,feather-agent,feather}` via `rename(2)`.
//! - Restarts services via a detached `systemd-run` watchdog that verifies `/api/v1/health`
//!   and automatically rolls back to the previous version if the new build fails to start.

use std::{
    cmp::Ordering,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::{CoreError, exec, protocol::Event};

pub const UPDATES_DIR: &str = "/var/lib/featheros/updates";
pub const INCOMING_DIR: &str = "/var/lib/featheros/updates/incoming";
pub const STAGING_DIR: &str = "/var/lib/featheros/updates/staging";
pub const ROLLBACK_DIR: &str = "/var/lib/featheros/updates/rollback";
pub const BIN_DIR: &str = "/usr/local/bin";
pub const BINARIES: &[&str] = &["feather-daemon", "feather-agent", "feather"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CloudRelease {
    pub version: String,
    pub channel: String,
    pub published_at: Option<String>,
    pub notes: String,
    pub asset_name: String,
    pub asset_url: String,
    pub asset_size: Option<u64>,
    pub sha256: Option<String>,
    pub sha256_url: Option<String>,
    pub html_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RollbackMeta {
    pub version: String,
    pub saved_at: u64,
    pub binaries: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LastUpdateRecord {
    pub status: String,
    pub from_version: String,
    pub to_version: String,
    pub timestamp: u64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SelfUpdateHostStatus {
    pub supported: bool,
    pub arch: String,
    pub bin_dir: String,
    pub installed_daemon_version: Option<String>,
    pub installed_agent_version: Option<String>,
    pub rollback_available: bool,
    pub rollback: Option<RollbackMeta>,
    pub last_update: Option<LastUpdateRecord>,
    pub note: Option<String>,
}

/// Canonical Feather OS release architecture name (`amd64` or `arm64`).
pub fn host_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    }
}

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// Parsed semver with optional prerelease tag (`0.2.0` > `0.2.0-beta.1` > `0.1.0`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
}

pub fn parse_semver(raw: &str) -> Option<SemVer> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let trimmed = trimmed.split('+').next()?.trim();
    let (core, pre) = match trimmed.split_once('-') {
        Some((c, p)) => (c, Some(p.to_owned()).filter(|s| !s.is_empty())),
        None => (trimmed, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(SemVer { major, minor, patch, pre })
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch)).then_with(|| {
            match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater, // release > prerelease
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => compare_prerelease(a, b),
            }
        })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease(a: &str, b: &str) -> Ordering {
    for (pa, pb) in a.split('.').zip(b.split('.')) {
        let ord = match (pa.parse::<u64>(), pb.parse::<u64>()) {
            (Ok(na), Ok(nb)) => na.cmp(&nb),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => pa.cmp(pb),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.split('.').count().cmp(&b.split('.').count())
}

/// Returns true if `candidate` is strictly newer than `current`.
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(c), Some(n)) => n > c,
        _ => candidate.trim().trim_start_matches(['v', 'V']) != current.trim().trim_start_matches(['v', 'V']),
    }
}

/// Validate a GitHub `owner/repo` string.
pub fn validate_github_repo(raw: &str) -> Result<String, CoreError> {
    let s = raw
        .trim()
        .trim_start_matches("https://github.com/")
        .trim_start_matches("http://github.com/")
        .trim_end_matches('/')
        .trim_end_matches(".git");
    let Some((owner, repo)) = s.split_once('/') else {
        return Err(CoreError::bad("GitHub repository must be in `owner/repo` format"));
    };
    if owner.is_empty() || repo.is_empty() || repo.contains('/') {
        return Err(CoreError::bad("GitHub repository must be in `owner/repo` format"));
    }
    let valid_part = |p: &str| {
        !p.is_empty()
            && p.len() <= 100
            && p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            && !p.starts_with('.')
            && !p.contains("..")
    };
    if !valid_part(owner) || !valid_part(repo) {
        return Err(CoreError::bad("GitHub repository contains invalid characters"));
    }
    Ok(format!("{owner}/{repo}"))
}

/// Validate a cloud feed or archive URL.
/// Requires `https://` for internet URLs; permits `http://` only for private RFC1918 LAN / localhost hosts.
pub fn validate_update_url(raw: &str) -> Result<String, CoreError> {
    let s = raw.trim();
    if s.is_empty() || s.len() > 1024 || s.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(CoreError::bad("invalid update URL"));
    }
    if s.starts_with("https://") {
        return Ok(s.to_owned());
    }
    if let Some(rest) = s.strip_prefix("http://") {
        let host = rest
            .split('/')
            .next()
            .unwrap_or("")
            .split(':')
            .next()
            .unwrap_or("");
        let is_private_lan = host == "localhost"
            || host == "127.0.0.1"
            || host.starts_with("10.")
            || host.starts_with("192.168.")
            || is_172_private(host);
        if is_private_lan {
            return Ok(s.to_owned());
        }
        return Err(CoreError::bad(
            "internet update URLs must use https:// (http:// is only allowed for private LAN addresses)",
        ));
    }
    Err(CoreError::bad("update URL must start with https://"))
}

fn is_172_private(host: &str) -> bool {
    let mut parts = host.split('.');
    if parts.next() != Some("172") {
        return false;
    }
    matches!(parts.next().and_then(|p| p.parse::<u8>().ok()), Some(16..=31))
}

/// Validate an optional SHA-256 hex digest (64 hex chars).
pub fn validate_sha256(raw: &str) -> Result<String, CoreError> {
    let s = raw.trim().to_ascii_lowercase();
    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(CoreError::bad("SHA-256 checksum must be 64 hexadecimal characters"));
    }
    Ok(s)
}

/// Validate a staged local archive path before the root agent touches it.
pub fn validate_archive_path(raw: &str) -> Result<PathBuf, CoreError> {
    let s = raw.trim();
    if s.is_empty() || s.len() > 512 || s.chars().any(|c| c.is_control() || c == ';') {
        return Err(CoreError::bad("invalid archive path"));
    }
    if !s.starts_with('/') {
        return Err(CoreError::bad("archive path must be absolute"));
    }
    if s.split('/').any(|p| p == "..") {
        return Err(CoreError::bad("archive path may not contain `..`"));
    }
    if !(s.starts_with(INCOMING_DIR)
        || s.starts_with(UPDATES_DIR)
        || s.starts_with("/tmp/feather-update-"))
    {
        return Err(CoreError::forbidden(
            "archive must reside under /var/lib/featheros/updates/ or /tmp/feather-update-*",
        ));
    }
    if !s.ends_with(".tar.gz") {
        return Err(CoreError::bad("update package must be a .tar.gz archive"));
    }
    Ok(PathBuf::from(s))
}

/// Parse a `SHA256SUMS.txt` or `.sha256` file and return the matching 64-hex digest for `asset_name`.
pub fn parse_sha256sums_for_asset(text: &str, asset_name: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    // Single-hash file (e.g., `feather-os-v0.2.0-linux-amd64.tar.gz.sha256`)
    if lines.len() == 1 {
        let token = lines[0].split_whitespace().next()?;
        if let Ok(hex) = validate_sha256(token) {
            return Some(hex);
        }
    }
    for line in lines {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else { continue };
        let Some(file) = parts.next() else { continue };
        let cleaned = file.trim_start_matches('*').rsplit('/').next().unwrap_or(file);
        if cleaned == asset_name
            && let Ok(hex) = validate_sha256(hash)
        {
            return Some(hex);
        }
    }
    None
}

/// Parse GitHub `/repos/{owner}/{repo}/releases` JSON and pick the newest compatible release
/// for `arch` (`amd64` / `arm64`) and `channel` (`stable` / `beta`).
pub fn parse_github_releases_json(
    json_str: &str,
    arch: &str,
    channel: &str,
) -> Result<Option<CloudRelease>, CoreError> {
    let val: Value = serde_json::from_str(json_str)
        .map_err(|e| CoreError::bad(format!("cannot parse GitHub releases JSON: {e}")))?;
    let list = match val {
        Value::Array(arr) => arr,
        Value::Object(_) => vec![val],
        _ => return Err(CoreError::bad("unexpected GitHub releases response")),
    };

    let mut best: Option<(SemVer, CloudRelease)> = None;
    let arch_aliases: &[&str] = match arch {
        "amd64" => &["linux-amd64", "linux-x86_64", "x86_64-unknown-linux"],
        "arm64" => &["linux-arm64", "linux-aarch64", "aarch64-unknown-linux"],
        other => &[other],
    };

    for rel in list {
        if rel.get("draft").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        let prerelease = rel.get("prerelease").and_then(Value::as_bool).unwrap_or(false);
        if channel == "stable" && prerelease {
            continue;
        }
        let Some(tag) = rel.get("tag_name").and_then(Value::as_str) else { continue };
        let Some(sv) = parse_semver(tag) else { continue };
        if channel == "stable" && sv.pre.is_some() {
            continue;
        }

        let Some(assets) = rel.get("assets").and_then(Value::as_array) else { continue };
        let matched = assets.iter().find(|a| {
            let name = a.get("name").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
            name.ends_with(".tar.gz")
                && name.contains("feather")
                && arch_aliases.iter().any(|alias| name.contains(alias))
        });
        let Some(asset) = matched else { continue };

        let asset_name = asset.get("name").and_then(Value::as_str).unwrap_or("").to_owned();
        let asset_url = asset.get("browser_download_url").and_then(Value::as_str).unwrap_or("").to_owned();
        if asset_url.is_empty() {
            continue;
        }
        let asset_size = asset.get("size").and_then(Value::as_u64);
        // GitHub API 2025+ sometimes provides asset `digest: "sha256:..."` directly!
        let inline_sha = asset
            .get("digest")
            .and_then(Value::as_str)
            .and_then(|d| d.strip_prefix("sha256:"))
            .and_then(|h| validate_sha256(h).ok());

        let sha256_url = assets
            .iter()
            .find(|a| {
                let n = a.get("name").and_then(Value::as_str).unwrap_or("");
                n == format!("{asset_name}.sha256")
                    || n.eq_ignore_ascii_case("SHA256SUMS")
                    || n.eq_ignore_ascii_case("SHA256SUMS.txt")
            })
            .and_then(|a| a.get("browser_download_url").and_then(Value::as_str))
            .map(str::to_owned);

        let candidate = CloudRelease {
            version: tag.trim_start_matches(['v', 'V']).to_owned(),
            channel: if prerelease || sv.pre.is_some() { "beta".into() } else { "stable".into() },
            published_at: rel.get("published_at").and_then(Value::as_str).map(str::to_owned),
            notes: rel.get("body").and_then(Value::as_str).unwrap_or("").to_owned(),
            asset_name,
            asset_url,
            asset_size,
            sha256: inline_sha,
            sha256_url,
            html_url: rel.get("html_url").and_then(Value::as_str).map(str::to_owned),
        };

        if best.as_ref().is_none_or(|(b_sv, _)| sv > *b_sv) {
            best = Some((sv, candidate));
        }
    }

    Ok(best.map(|(_, r)| r))
}

/// Parse a custom HTTPS `manifest.json` feed.
/// Supports either a single release object:
/// `{ "version": "0.2.0", "notes": "...", "assets": { "amd64": { "url": "...", "sha256": "...", "size": 123 } } }`
/// or a channel-keyed wrapper:
/// `{ "stable": { ... }, "beta": { ... } }`
pub fn parse_custom_manifest_json(
    json_str: &str,
    arch: &str,
    channel: &str,
) -> Result<Option<CloudRelease>, CoreError> {
    let val: Value = serde_json::from_str(json_str)
        .map_err(|e| CoreError::bad(format!("cannot parse update manifest JSON: {e}")))?;

    let entry = if val.get(channel).is_some() {
        val.get(channel)
    } else if channel == "beta" && val.get("stable").is_some() {
        val.get("stable")
    } else {
        Some(&val)
    };
    let Some(obj) = entry.and_then(Value::as_object) else {
        return Ok(None);
    };

    let Some(version) = obj.get("version").and_then(Value::as_str) else {
        return Err(CoreError::bad("manifest missing `version` field"));
    };
    let Some(asset) = obj.get("assets").and_then(|a| a.get(arch)).and_then(Value::as_object) else {
        return Ok(None);
    };
    let Some(url) = asset.get("url").and_then(Value::as_str) else {
        return Err(CoreError::bad(format!("manifest asset for `{arch}` missing `url`")));
    };
    validate_update_url(url)?;

    let sha256 = match asset.get("sha256").and_then(Value::as_str) {
        Some(h) if !h.trim().is_empty() => Some(validate_sha256(h)?),
        _ => None,
    };
    let asset_name = asset
        .get("name")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| url.rsplit('/').next().unwrap_or("feather-update.tar.gz").to_owned());

    Ok(Some(CloudRelease {
        version: version.trim().trim_start_matches(['v', 'V']).to_owned(),
        channel: obj.get("channel").and_then(Value::as_str).unwrap_or(channel).to_owned(),
        published_at: obj.get("publishedAt").and_then(Value::as_str).map(str::to_owned),
        notes: obj.get("notes").and_then(Value::as_str).unwrap_or("").to_owned(),
        asset_name,
        asset_url: url.to_owned(),
        asset_size: asset.get("size").and_then(Value::as_u64),
        sha256,
        sha256_url: None,
        html_url: obj.get("htmlUrl").and_then(Value::as_str).map(str::to_owned),
    }))
}

/// Inspect the host's installed binaries, rollback slot, and last update outcome.
pub async fn probe_host_status() -> SelfUpdateHostStatus {
    let arch = host_arch().to_owned();
    let rollback_meta_path = Path::new(ROLLBACK_DIR).join("rollback.json");
    let rollback: Option<RollbackMeta> = std::fs::read_to_string(&rollback_meta_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());
    let rollback_available = rollback.is_some()
        && Path::new(ROLLBACK_DIR).join("feather-daemon").is_file()
        && Path::new(ROLLBACK_DIR).join("feather-agent").is_file();

    let last_update: Option<LastUpdateRecord> = std::fs::read_to_string(Path::new(UPDATES_DIR).join("last-update.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());

    if cfg!(not(target_os = "linux")) {
        return SelfUpdateHostStatus {
            supported: false,
            arch,
            bin_dir: BIN_DIR.into(),
            installed_daemon_version: Some(env!("CARGO_PKG_VERSION").into()),
            installed_agent_version: Some(env!("CARGO_PKG_VERSION").into()),
            rollback_available,
            rollback,
            last_update,
            note: Some(format!(
                "Live binary self-updates run on Linux hosts (currently running on {}). Checking feeds still works.",
                std::env::consts::OS
            )),
        };
    }

    let installed_daemon_version = read_binary_version(Path::new(BIN_DIR).join("feather-daemon")).await;
    let installed_agent_version = read_binary_version(Path::new(BIN_DIR).join("feather-agent")).await;

    SelfUpdateHostStatus {
        supported: Path::new(BIN_DIR).join("feather-daemon").is_file(),
        arch,
        bin_dir: BIN_DIR.into(),
        installed_daemon_version,
        installed_agent_version,
        rollback_available,
        rollback,
        last_update,
        note: None,
    }
}

async fn read_binary_version(path: PathBuf) -> Option<String> {
    if !path.is_file() {
        return None;
    }
    let out = exec::run(&path.to_string_lossy(), &["--version".into()], None, Duration::from_secs(5))
        .await
        .ok()?;
    if out.code != 0 {
        return None;
    }
    out.stdout.split_whitespace().last().map(str::to_owned)
}

async fn emit(tx: &mpsc::Sender<Event>, stream: &'static str, text: impl Into<String>) {
    let _ = tx.send(Event::Line { stream: stream.into(), text: text.into() }).await;
}

/// Verify an ELF binary header matches this Linux host architecture.
pub fn verify_elf_for_host(path: &Path) -> Result<(), CoreError> {
    let bytes = std::fs::read(path)
        .map_err(|e| CoreError::bad(format!("cannot read {}: {e}", path.display())))?;
    if bytes.len() < 20 {
        return Err(CoreError::bad(format!("{} is too small to be a valid binary", path.display())));
    }
    if &bytes[0..4] != b"\x7fELF" {
        return Err(CoreError::bad(format!("{} is not a valid Linux ELF binary", path.display())));
    }
    if bytes[4] != 2 || bytes[5] != 1 {
        return Err(CoreError::bad(format!("{} is not a 64-bit little-endian ELF binary", path.display())));
    }
    let e_machine = u16::from_le_bytes([bytes[18], bytes[19]]);
    let expected = match host_arch() {
        "amd64" => 62u16,  // EM_X86_64
        "arm64" => 183u16, // EM_AARCH64
        _ => e_machine,
    };
    if e_machine != expected {
        return Err(CoreError::bad(format!(
            "{} architecture mismatch (ELF machine {e_machine}, expected {expected} for {})",
            path.display(),
            host_arch()
        )));
    }
    Ok(())
}

/// Locate the extracted binaries inside a staging directory (flat or 1-level nested folder).
fn locate_staged_binaries(stage_dir: &Path) -> Result<PathBuf, CoreError> {
    let has_all = |dir: &Path| BINARIES.iter().all(|b| dir.join(b).is_file());
    if has_all(stage_dir) {
        return Ok(stage_dir.to_path_buf());
    }
    if let Ok(entries) = std::fs::read_dir(stage_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() && has_all(&p) {
                return Ok(p);
            }
        }
    }
    Err(CoreError::bad(
        "update archive must contain `feather-daemon`, `feather-agent`, and `feather` binaries",
    ))
}

/// Read configured HTTP port from `/etc/featheros/config.toml` (defaults to 8080).
fn detect_health_port() -> u16 {
    let Ok(raw) = std::fs::read_to_string("/etc/featheros/config.toml") else {
        return 8080;
    };
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("http_port")
            && let Some((_, val)) = rest.split_once('=')
            && let Ok(port) = val.trim().parse::<u16>()
        {
            return port;
        }
    }
    8080
}

/// Write the detached watchdog restart script and trigger it via `systemd-run`.
async fn spawn_restart_watchdog(
    from_version: &str,
    to_version: &str,
    tx: &mpsc::Sender<Event>,
) -> Result<(), CoreError> {
    let health_port = detect_health_port();
    let script_path = Path::new(UPDATES_DIR).join("apply-restart.sh");
    let script = r#"#!/usr/bin/env bash
set -uo pipefail
FROM_VER="${1:-unknown}"
TO_VER="${2:-unknown}"
PORT="${3:-8080}"
ROLLBACK_DIR="/var/lib/featheros/updates/rollback"
STATUS_FILE="/var/lib/featheros/updates/last-update.json"

write_status() {
  local st="$1" msg="$2"
  local ts
  ts="$(date +%s)"
  cat > "${STATUS_FILE}.tmp" <<EOF
{"status":"${st}","fromVersion":"${FROM_VER}","toVersion":"${TO_VER}","timestamp":${ts},"message":"${msg}"}
EOF
  mv -f "${STATUS_FILE}.tmp" "${STATUS_FILE}"
}

sleep 1.5
systemctl restart feather-agent.service || true
sleep 0.5
systemctl restart featheros.service || true

healthy=0
for _ in $(seq 1 25); do
  if systemctl is-active --quiet feather-agent.service && systemctl is-active --quiet featheros.service; then
    if curl -sf --max-time 2 "http://127.0.0.1:${PORT}/api/v1/health" >/dev/null 2>&1 \
       || curl -skf --max-time 2 "https://127.0.0.1:8443/api/v1/health" >/dev/null 2>&1; then
      healthy=1
      break
    fi
  fi
  sleep 1
done

if [[ "$healthy" -eq 1 ]]; then
  write_status "ok" "Updated cleanly to ${TO_VER} and passed health check."
  exit 0
fi

# Automatic rollback if the new version failed health check!
if [[ -f "${ROLLBACK_DIR}/feather-daemon" && -f "${ROLLBACK_DIR}/feather-agent" ]]; then
  for bin in feather-daemon feather-agent feather; do
    if [[ -f "${ROLLBACK_DIR}/${bin}" ]]; then
      install -m 0755 "${ROLLBACK_DIR}/${bin}" "/usr/local/bin/${bin}.rollback"
      mv -f "/usr/local/bin/${bin}.rollback" "/usr/local/bin/${bin}"
    fi
  done
  systemctl restart feather-agent.service || true
  sleep 0.5
  systemctl restart featheros.service || true
  write_status "rolled_back" "New build ${TO_VER} failed health check; automatically rolled back to ${FROM_VER}."
else
  write_status "failed" "New build ${TO_VER} failed health check and no rollback snapshot was available."
fi
exit 1
"#;
    std::fs::create_dir_all(UPDATES_DIR)
        .map_err(|e| CoreError::internal(format!("cannot create {UPDATES_DIR}: {e}")))?;
    std::fs::write(&script_path, script)
        .map_err(|e| CoreError::internal(format!("cannot write watchdog script: {e}")))?;
    let _ = exec::run("chmod", &["0755".into(), script_path.to_string_lossy().into()], None, Duration::from_secs(5)).await;

    let unit = format!("feather-self-update-{}", now_unix());
    emit(tx, "stdout", format!("Scheduling atomic service restart with auto-rollback watchdog ({unit})…")).await;
    let out = exec::run(
        "systemd-run",
        &[
            format!("--unit={unit}"),
            "--collect".into(),
            "--no-block".into(),
            "/bin/bash".into(),
            script_path.to_string_lossy().into(),
            from_version.to_owned(),
            to_version.to_owned(),
            health_port.to_string(),
        ],
        None,
        Duration::from_secs(15),
    )
    .await?;
    if out.code != 0 {
        return Err(CoreError::internal(format!(
            "systemd-run failed to schedule restart: {}",
            out.stderr.trim()
        )));
    }
    emit(tx, "stdout", "Restart scheduled. Feather OS will reconnect automatically in ~3 seconds.").await;
    Ok(())
}

/// Apply a verified `.tar.gz` update bundle atomically as root via `feather-agent`.
pub async fn install_archive_stream(
    archive_path: &str,
    expected_sha256: Option<&str>,
    target_version: &str,
    tx: &mpsc::Sender<Event>,
) -> Result<i32, CoreError> {
    let archive = validate_archive_path(archive_path)?;
    if let Some(h) = expected_sha256 {
        validate_sha256(h)?;
    }
    if cfg!(not(target_os = "linux")) {
        return Err(CoreError::unavailable("Feather OS self-update requires Linux"));
    }
    if !archive.is_file() {
        return Err(CoreError::not_found(format!("archive not found: {}", archive.display())));
    }

    // 1. Verify SHA-256 checksum on disk inside the root agent
    emit(tx, "stdout", format!("Verifying archive integrity ({})…", archive.display())).await;
    let sum_out = exec::run("sha256sum", &[archive.to_string_lossy().into()], None, Duration::from_secs(60)).await?;
    if sum_out.code != 0 {
        return Err(CoreError::internal(format!("sha256sum failed: {}", sum_out.stderr.trim())));
    }
    let actual_sha = sum_out
        .stdout
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if let Some(expected) = expected_sha256 {
        let exp = validate_sha256(expected)?;
        if actual_sha != exp {
            return Err(CoreError::bad(format!(
                "SHA-256 mismatch! Expected {exp}, got {actual_sha}. Aborting update."
            )));
        }
        emit(tx, "stdout", format!("SHA-256 verified: {actual_sha}")).await;
    } else {
        emit(tx, "stdout", format!("Archive SHA-256: {actual_sha}")).await;
    }

    // 2. Extract to an isolated staging directory
    let stage = PathBuf::from(STAGING_DIR).join(format!("stage-{}", now_unix()));
    std::fs::create_dir_all(&stage)
        .map_err(|e| CoreError::internal(format!("cannot create staging directory: {e}")))?;

    let result: Result<i32, CoreError> = async {
        emit(tx, "stdout", "Extracting update package into staging directory…").await;
        let tar_out = exec::run(
            "tar",
            &[
                "-xzf".into(),
                archive.to_string_lossy().into(),
                "-C".into(),
                stage.to_string_lossy().into(),
                "--no-same-owner".into(),
            ],
            None,
            Duration::from_secs(120),
        )
        .await?;
        if tar_out.code != 0 {
            return Err(CoreError::bad(format!("tar extraction failed: {}", tar_out.stderr.trim())));
        }

        let bin_root = locate_staged_binaries(&stage)?;
        emit(tx, "stdout", "Running pre-flight ELF & executable checks on new binaries…").await;
        for bin in BINARIES {
            let p = bin_root.join(bin);
            verify_elf_for_host(&p)?;
            let _ = exec::run("chmod", &["0755".into(), p.to_string_lossy().into()], None, Duration::from_secs(5)).await;
        }
        let new_daemon_ver = read_binary_version(bin_root.join("feather-daemon"))
            .await
            .ok_or_else(|| CoreError::bad("staged feather-daemon failed `--version` pre-flight check"))?;
        let new_agent_ver = read_binary_version(bin_root.join("feather-agent"))
            .await
            .ok_or_else(|| CoreError::bad("staged feather-agent failed `--version` pre-flight check"))?;
        emit(
            tx,
            "stdout",
            format!("Pre-flight passed: feather-daemon {new_daemon_ver}, feather-agent {new_agent_ver} ({})", host_arch()),
        )
        .await;

        // 3. Back up current installed binaries to rollback slot
        let from_version = read_binary_version(Path::new(BIN_DIR).join("feather-daemon"))
            .await
            .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned());
        let rollback_dir = Path::new(ROLLBACK_DIR);
        std::fs::create_dir_all(rollback_dir)
            .map_err(|e| CoreError::internal(format!("cannot create rollback dir: {e}")))?;
        let mut backed_up = Vec::new();
        for bin in BINARIES {
            let cur = Path::new(BIN_DIR).join(bin);
            if cur.is_file() {
                let dst = rollback_dir.join(format!("{bin}.tmp"));
                std::fs::copy(&cur, &dst)
                    .map_err(|e| CoreError::internal(format!("failed backing up {bin}: {e}")))?;
                std::fs::rename(&dst, rollback_dir.join(bin))
                    .map_err(|e| CoreError::internal(format!("failed finalizing backup for {bin}: {e}")))?;
                backed_up.push((*bin).to_owned());
            }
        }
        let meta = RollbackMeta {
            version: from_version.clone(),
            saved_at: now_unix(),
            binaries: backed_up,
        };
        let meta_json = serde_json::to_string_pretty(&meta).unwrap_or_default();
        let _ = std::fs::write(rollback_dir.join("rollback.json"), meta_json);
        emit(tx, "stdout", format!("Saved rollback snapshot of v{from_version} to {ROLLBACK_DIR}")).await;

        // 4. Atomically install new binaries into /usr/local/bin
        emit(tx, "stdout", format!("Atomically installing binaries to {BIN_DIR}…")).await;
        for bin in BINARIES {
            let src = bin_root.join(bin);
            let tmp_dst = Path::new(BIN_DIR).join(format!("{bin}.new"));
            let final_dst = Path::new(BIN_DIR).join(bin);
            let inst = exec::run(
                "install",
                &[
                    "-m".into(),
                    "0755".into(),
                    src.to_string_lossy().into(),
                    tmp_dst.to_string_lossy().into(),
                ],
                None,
                Duration::from_secs(30),
            )
            .await?;
            if inst.code != 0 {
                return Err(CoreError::internal(format!("install failed for {bin}: {}", inst.stderr.trim())));
            }
            std::fs::rename(&tmp_dst, &final_dst)
                .map_err(|e| CoreError::internal(format!("atomic swap failed for {bin}: {e}")))?;
        }
        emit(tx, "stdout", "All 3 binaries swapped atomically (config, database, and Docker stacks untouched).").await;

        // 5. Spawn detached restart watchdog with automatic rollback on failure
        let resolved_target = if target_version.trim().is_empty() {
            new_daemon_ver.as_str()
        } else {
            target_version.trim()
        };
        spawn_restart_watchdog(&from_version, resolved_target, tx).await?;
        Ok(0)
    }
    .await;

    // Always clean up staging & incoming archive
    let _ = std::fs::remove_dir_all(&stage);
    let _ = std::fs::remove_file(&archive);
    result
}

/// Roll back `/usr/local/bin/{feather-daemon,feather-agent,feather}` to the saved rollback snapshot.
pub async fn rollback_stream(tx: &mpsc::Sender<Event>) -> Result<i32, CoreError> {
    if cfg!(not(target_os = "linux")) {
        return Err(CoreError::unavailable("Feather OS rollback requires Linux"));
    }
    let rollback_dir = Path::new(ROLLBACK_DIR);
    let meta: RollbackMeta = std::fs::read_to_string(rollback_dir.join("rollback.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .ok_or_else(|| CoreError::not_found("no rollback snapshot is available"))?;

    let from_version = read_binary_version(Path::new(BIN_DIR).join("feather-daemon"))
        .await
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned());

    emit(tx, "stdout", format!("Validating rollback snapshot v{}…", meta.version)).await;
    for bin in &meta.binaries {
        let p = rollback_dir.join(bin);
        if !p.is_file() {
            return Err(CoreError::not_found(format!("rollback binary missing: {bin}")));
        }
        verify_elf_for_host(&p)?;
    }

    emit(tx, "stdout", format!("Restoring Feather OS v{} atomically…", meta.version)).await;
    for bin in &meta.binaries {
        let src = rollback_dir.join(bin);
        let tmp = Path::new(BIN_DIR).join(format!("{bin}.rollback"));
        let dst = Path::new(BIN_DIR).join(bin);
        let inst = exec::run(
            "install",
            &["-m".into(), "0755".into(), src.to_string_lossy().into(), tmp.to_string_lossy().into()],
            None,
            Duration::from_secs(30),
        )
        .await?;
        if inst.code != 0 {
            return Err(CoreError::internal(format!("failed restoring {bin}: {}", inst.stderr.trim())));
        }
        std::fs::rename(&tmp, &dst)
            .map_err(|e| CoreError::internal(format!("atomic rollback swap failed for {bin}: {e}")))?;
    }

    spawn_restart_watchdog(&from_version, &meta.version, tx).await?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_ordering_handles_prereleases() {
        assert!(is_newer_version("0.1.0", "0.2.0"));
        assert!(is_newer_version("0.1.0", "v0.2.0-beta.1"));
        assert!(is_newer_version("0.2.0-beta.1", "0.2.0-beta.2"));
        assert!(is_newer_version("0.2.0-beta.2", "0.2.0"));
        assert!(!is_newer_version("0.2.0", "0.2.0"));
        assert!(!is_newer_version("0.2.0", "0.1.9"));
        assert!(!is_newer_version("0.2.0", "0.2.0-beta.1"));
    }

    #[test]
    fn validates_github_repos_and_urls() {
        assert_eq!(validate_github_repo("example/FeatherOS").unwrap(), "example/FeatherOS");
        assert_eq!(
            validate_github_repo("https://github.com/example/FeatherOS.git").unwrap(),
            "example/FeatherOS"
        );
        assert!(validate_github_repo("not-a-repo").is_err());
        assert!(validate_github_repo("../etc/passwd").is_err());

        assert!(validate_update_url("https://updates.example.com/manifest.json").is_ok());
        assert!(validate_update_url("http://192.168.1.50:9000/manifest.json").is_ok());
        assert!(validate_update_url("http://evil.example.com/manifest.json").is_err());
        assert!(validate_update_url("file:///etc/passwd").is_err());
    }

    #[test]
    fn validates_archive_paths_strictly() {
        assert!(validate_archive_path("/var/lib/featheros/updates/incoming/pkg.tar.gz").is_ok());
        assert!(validate_archive_path("/tmp/feather-update-123.tar.gz").is_ok());
        assert!(validate_archive_path("/var/lib/featheros/updates/../etc/shadow.tar.gz").is_err());
        assert!(validate_archive_path("/etc/passwd").is_err());
        assert!(validate_archive_path("/var/lib/featheros/updates/bad.zip").is_err());
    }

    #[test]
    fn parses_github_releases_for_stable_and_beta() {
        let json = r#"[
          {
            "tag_name": "v0.3.0-beta.1",
            "prerelease": true,
            "draft": false,
            "published_at": "2026-12-03T00:00:00Z",
            "body": "Beta notes",
            "html_url": "https://github.com/test/feather/releases/tag/v0.3.0-beta.1",
            "assets": [
              {
                "name": "feather-os-v0.3.0-beta.1-linux-amd64.tar.gz",
                "browser_download_url": "https://github.com/test/feather/releases/download/v0.3.0-beta.1/feather-os-v0.3.0-beta.1-linux-amd64.tar.gz",
                "size": 25000000
              }
            ]
          },
          {
            "tag_name": "v0.2.0",
            "prerelease": false,
            "draft": false,
            "published_at": "2026-12-02T00:00:00Z",
            "body": "Stable release",
            "html_url": "https://github.com/test/feather/releases/tag/v0.2.0",
            "assets": [
              {
                "name": "feather-os-v0.2.0-linux-amd64.tar.gz",
                "browser_download_url": "https://github.com/test/feather/releases/download/v0.2.0/feather-os-v0.2.0-linux-amd64.tar.gz",
                "size": 24000000,
                "digest": "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
              },
              {
                "name": "SHA256SUMS.txt",
                "browser_download_url": "https://github.com/test/feather/releases/download/v0.2.0/SHA256SUMS.txt"
              }
            ]
          }
        ]"#;

        let stable = parse_github_releases_json(json, "amd64", "stable").unwrap().unwrap();
        assert_eq!(stable.version, "0.2.0");
        assert_eq!(
            stable.sha256.as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert!(stable.sha256_url.is_some());

        let beta = parse_github_releases_json(json, "amd64", "beta").unwrap().unwrap();
        assert_eq!(beta.version, "0.3.0-beta.1");
        assert_eq!(beta.channel, "beta");
    }

    #[test]
    fn parses_custom_manifest_and_sha256sums() {
        let manifest = r#"{
          "stable": {
            "version": "0.2.1",
            "notes": "Hotfix",
            "assets": {
              "amd64": {
                "url": "https://cdn.example.com/feather-os-v0.2.1-linux-amd64.tar.gz",
                "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "size": 24123456
              }
            }
          }
        }"#;
        let rel = parse_custom_manifest_json(manifest, "amd64", "stable").unwrap().unwrap();
        assert_eq!(rel.version, "0.2.1");
        assert_eq!(rel.asset_name, "feather-os-v0.2.1-linux-amd64.tar.gz");
        assert_eq!(
            rel.sha256.as_deref(),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );

        let sums = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb  feather-os-v0.2.1-linux-amd64.tar.gz\n";
        assert_eq!(
            parse_sha256sums_for_asset(sums, "feather-os-v0.2.1-linux-amd64.tar.gz").as_deref(),
            Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
        );
    }
}
