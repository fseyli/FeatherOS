//! PeerDrop for Windows: send files to your other paired devices through the
//! Feather server, and receive files sent to this PC into
//! `Downloads\Feather PeerDrop`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};

/// The server accepts PeerDrop uploads up to this size.
pub const MAX_SEND_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerDevice {
    pub id: i64,
    pub device_name: String,
    pub platform: String,
    pub last_seen_at: Option<i64>,
    #[serde(default)]
    pub online: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Transfer {
    pub id: i64,
    pub from_name: String,
    pub to_device: i64,
    pub to_name: String,
    pub file_name: String,
    pub size: i64,
    pub created_at: i64,
    pub delivered_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReceivedFile {
    pub file_name: String,
    pub from_name: String,
    pub saved_to: String,
    pub size: i64,
}

fn url(base: &str, path: &str) -> String {
    format!("{}/api/v1{}", base.trim_end_matches('/'), path)
}

pub async fn devices(client: &reqwest::Client, base: &str, token: &str) -> anyhow::Result<Vec<PeerDevice>> {
    let resp = client
        .get(url(base, "/peerdrop/devices"))
        .bearer_auth(token)
        .timeout(Duration::from_secs(6))
        .send()
        .await
        .context("could not reach the server")?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        bail!("this server does not support PeerDrop yet — update Feather OS");
    }
    if !resp.status().is_success() {
        bail!("PeerDrop devices: HTTP {}", resp.status());
    }
    let v: serde_json::Value = resp.json().await?;
    Ok(serde_json::from_value(v["devices"].clone()).unwrap_or_default())
}

fn encode_name(name: &str) -> String {
    name.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~ ()".contains(&b) {
                if b == b' ' { "%20".to_owned() } else { (b as char).to_string() }
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn decode_name(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Send one local file to `to` (a device id, or `server` for /DATA/Inbox).
pub async fn send_file(client: &reqwest::Client, base: &str, token: &str, path: &Path, to: &str) -> anyhow::Result<()> {
    let meta = tokio::fs::metadata(path).await.with_context(|| format!("cannot read {}", path.display()))?;
    if !meta.is_file() {
        bail!("{} is not a file", path.display());
    }
    if meta.len() > MAX_SEND_BYTES {
        bail!("{} is larger than 128 MB", path.display());
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_owned();
    let bytes = tokio::fs::read(path).await?;
    let resp = client
        .post(url(base, &format!("/peerdrop/send?to={to}")))
        .bearer_auth(token)
        .header("X-Filename", encode_name(&name))
        .timeout(Duration::from_secs(600))
        .body(bytes)
        .send()
        .await
        .context("upload failed")?;
    if !resp.status().is_success() {
        let status = resp.status();
        bail!("sending {name} failed ({status}): {}", resp.text().await.unwrap_or_default());
    }
    Ok(())
}

/// Folder that received files go to.
pub fn receive_dir() -> PathBuf {
    dirs::download_dir()
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")))
        .join("Feather PeerDrop")
}

fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let safe: String = name.chars().filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && !c.is_control()).collect();
    let safe = if safe.trim().is_empty() { "file".to_owned() } else { safe };
    let mut candidate = dir.join(&safe);
    let (stem, ext) = match safe.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_owned(), format!(".{e}")),
        _ => (safe.clone(), String::new()),
    };
    let mut n = 1;
    while candidate.exists() {
        candidate = dir.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    candidate
}

/// Download every file waiting for this PC, save it, and acknowledge it.
pub async fn receive_pending(client: &reqwest::Client, base: &str, token: &str) -> anyhow::Result<Vec<ReceivedFile>> {
    let resp = client.get(url(base, "/peerdrop/inbox")).bearer_auth(token).timeout(Duration::from_secs(6)).send().await?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(vec![]);
    }
    if !resp.status().is_success() {
        bail!("PeerDrop inbox: HTTP {}", resp.status());
    }
    let pending: Vec<Transfer> = resp.json().await?;
    let mut received = Vec::new();
    if pending.is_empty() {
        return Ok(received);
    }
    let dir = receive_dir();
    tokio::fs::create_dir_all(&dir).await?;
    for t in pending {
        let file = client
            .get(url(base, &format!("/peerdrop/files/{}", t.id)))
            .bearer_auth(token)
            .timeout(Duration::from_secs(600))
            .send()
            .await?;
        if !file.status().is_success() {
            continue;
        }
        let name = file
            .headers()
            .get("x-filename")
            .and_then(|v| v.to_str().ok())
            .map(decode_name)
            .unwrap_or_else(|| t.file_name.clone());
        let bytes = file.bytes().await?;
        let dest = unique_path(&dir, &name);
        tokio::fs::write(&dest, &bytes).await?;
        let _ = client
            .post(url(base, &format!("/peerdrop/files/{}/ack", t.id)))
            .bearer_auth(token)
            .timeout(Duration::from_secs(6))
            .send()
            .await;
        received.push(ReceivedFile { file_name: name, from_name: t.from_name, saved_to: dest.display().to_string(), size: t.size });
    }
    Ok(received)
}

pub async fn recent(client: &reqwest::Client, base: &str, token: &str) -> anyhow::Result<Vec<Transfer>> {
    let resp = client.get(url(base, "/peerdrop/recent")).bearer_auth(token).timeout(Duration::from_secs(6)).send().await?;
    if !resp.status().is_success() {
        return Ok(vec![]);
    }
    Ok(resp.json().await.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_roundtrip() {
        for n in ["IMG_2041.HEIC", "café note.txt", "a+b&c.pdf"] {
            assert_eq!(decode_name(&encode_name(n)), n);
        }
    }

    #[test]
    fn unique_names() {
        let dir = std::env::temp_dir().join("feather-pd-test");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("x.txt"), b"1").unwrap();
        assert_eq!(unique_path(&dir, "x.txt").file_name().unwrap(), "x (1).txt");
        assert_eq!(unique_path(&dir, "a/b\\c.txt").file_name().unwrap(), "abc.txt");
    }
}
