//! "New PC in one click": save this PC's setup to Feather, restore it on a
//! new or reset PC. Saved: installed apps (winget list), mapped drives,
//! printers (names, to re-add), Explorer settings, the watch folders and —
//! only when asked — Wi-Fi profiles with their passwords. App licences and
//! app settings that apps don't export can't be moved; Windows itself isn't
//! copied.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::State;

use crate::AppState;

const FOLDER: &str = "PC-profile";

#[cfg(windows)]
fn hidden(cmd: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000)
}
#[cfg(not(windows))]
fn hidden(cmd: &mut Command) -> &mut Command {
    cmd
}

fn run(program: &str, args: &[&str]) -> Option<String> {
    let out = hidden(&mut Command::new(program)).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Drive {
    letter: String,
    remote: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    saved_at: i64,
    computer_name: String,
    device_id: String,
    apps: usize,
    drives: Vec<Drive>,
    printers: Vec<String>,
    wifi: Vec<String>,
    watch_folders: Vec<Value>,
    files: Vec<String>,
}

/// "net use" lines: "OK           Z:        \\server\share   Microsoft Windows Network"
fn mapped_drives() -> Vec<Drive> {
    run("net", &["use"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let first = it.next()?;
            let (letter, remote) = if first.ends_with(':') { (first, it.next()?) } else { (it.next()?, it.next()?) };
            (letter.len() == 2 && letter.ends_with(':') && remote.starts_with("\\\\")).then(|| Drive { letter: letter.into(), remote: remote.into() })
        })
        .collect()
}

fn printers() -> Vec<String> {
    run("powershell", &["-NoProfile", "-Command", "Get-Printer | Where-Object {$_.Type -eq 'Connection' -or $_.PortName -like 'IP_*' -or $_.PortName -like 'WSD*'} | ForEach-Object {$_.Name}"])
        .unwrap_or_default()
        .lines()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

async fn upload(state: &Arc<AppState>, base: &str, token: &str, device: &str, name: &str, bytes: Vec<u8>) -> Result<(), String> {
    let resp = state
        .http
        .post(format!("{base}/api/v1/sync/upload"))
        .bearer_auth(token)
        .header("X-Device-Id", device)
        .header("X-Target-Folder", FOLDER)
        .header("X-Rel-Path", name)
        .body(bytes)
        .timeout(std::time::Duration::from_secs(120))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if resp.status().is_success() { Ok(()) } else { Err(format!("Saving {name} failed ({})", resp.status())) }
}

async fn download(state: &Arc<AppState>, base: &str, token: &str, path: &str) -> Result<Vec<u8>, String> {
    let url = reqwest::Url::parse_with_params(&format!("{base}/api/v1/files/download"), &[("path", path)]).map_err(|e| e.to_string())?;
    let resp = state.http.get(url).bearer_auth(token).timeout(std::time::Duration::from_secs(600)).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("{path}: the server answered {}", resp.status()));
    }
    Ok(resp.bytes().await.map_err(|e| e.to_string())?.to_vec())
}

async fn list(state: &Arc<AppState>, base: &str, token: &str, path: &str) -> Result<Vec<Value>, String> {
    let url = reqwest::Url::parse_with_params(&format!("{base}/api/v1/files/list"), &[("path", path)]).map_err(|e| e.to_string())?;
    let v: Value = state.http.get(url).bearer_auth(token).send().await.map_err(|e| e.to_string())?.json().await.map_err(|e| e.to_string())?;
    Ok(v["entries"].as_array().cloned().unwrap_or_default())
}

/// Saves this PC's setup to `/Backups/<this PC>/PC-profile/`.
#[tauri::command]
pub async fn pc_profile_save(state: State<'_, Arc<AppState>>, include_wifi: bool) -> Result<Profile, String> {
    let (base, token) = crate::media_endpoint(&state).await?;
    let (device, folders) = {
        let cfg = state.cfg.lock().unwrap_or_else(|e| e.into_inner());
        (cfg.device_id.clone(), cfg.watch_folders.clone())
    };
    let tmp = std::env::temp_dir().join(format!("feather-pc-profile-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let mut files = Vec::new();

    // Installed apps that winget knows how to install again.
    let apps_file = tmp.join("apps.json");
    let mut apps = 0;
    if run("winget", &["export", "-o", &apps_file.display().to_string(), "--accept-source-agreements"]).is_some() || apps_file.exists() {
        if let Ok(text) = std::fs::read_to_string(&apps_file) {
            apps = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v["Sources"].as_array().map(|s| s.iter().map(|x| x["Packages"].as_array().map_or(0, Vec::len)).sum()))
                .unwrap_or(0);
            files.push(("apps.json".to_string(), text.into_bytes()));
        }
    }
    // Explorer settings (file extensions, hidden files, taskbar layout options).
    let reg_file = tmp.join("explorer.reg");
    if run("reg", &["export", "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced", &reg_file.display().to_string(), "/y"]).is_some()
        && let Ok(b) = std::fs::read(&reg_file)
    {
        files.push(("explorer.reg".to_string(), b));
    }
    // Wi-Fi profiles (passwords included) only when asked.
    let mut wifi = Vec::new();
    if include_wifi {
        let dir = tmp.join("wifi");
        let _ = std::fs::create_dir_all(&dir);
        let _ = run("netsh", &["wlan", "export", "profile", "key=clear", &format!("folder={}", dir.display())]);
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if let Ok(b) = std::fs::read(e.path()) {
                    wifi.push(name.trim_end_matches(".xml").to_string());
                    files.push((format!("wifi/{name}"), b));
                }
            }
        }
    }
    let profile = Profile {
        saved_at: chrono_now(),
        computer_name: std::env::var("COMPUTERNAME").unwrap_or_default(),
        device_id: device.clone(),
        apps,
        drives: mapped_drives(),
        printers: printers(),
        wifi,
        watch_folders: folders.iter().map(|f| json!({ "localPath": f.local_path, "targetFolder": f.target_folder })).collect(),
        files: files.iter().map(|(n, _)| n.clone()).collect(),
    };
    for (name, bytes) in files {
        upload(&state, &base, &token, &device, &name, bytes).await?;
    }
    upload(&state, &base, &token, &device, "profile.json", serde_json::to_vec_pretty(&profile).map_err(|e| e.to_string())?).await?;
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(profile)
}

fn chrono_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Every saved PC profile on the server.
#[tauri::command]
pub async fn pc_profile_list(state: State<'_, Arc<AppState>>) -> Result<Vec<Profile>, String> {
    let (base, token) = crate::media_endpoint(&state).await?;
    let mut out = Vec::new();
    for dev in list(&state, &base, &token, "/Backups").await? {
        let Some(path) = dev["path"].as_str() else { continue };
        if dev["kind"].as_str() != Some("dir") {
            continue;
        }
        if let Ok(bytes) = download(&state, &base, &token, &format!("{path}/{FOLDER}/profile.json")).await
            && let Ok(p) = serde_json::from_slice::<Profile>(&bytes)
        {
            out.push(p);
        }
    }
    out.sort_by_key(|p| -p.saved_at);
    Ok(out)
}

/// Copies one backed-up folder back to this PC (files that are missing here).
async fn restore_folder(state: &Arc<AppState>, base: &str, token: &str, remote: &str, local: &Path, log: &mut Vec<String>) -> Result<u64, String> {
    let mut count = 0;
    let mut stack = vec![(remote.to_string(), local.to_path_buf())];
    while let Some((r, l)) = stack.pop() {
        let _ = std::fs::create_dir_all(&l);
        for e in list(state, base, token, &r).await? {
            let (Some(name), Some(path)) = (e["name"].as_str(), e["path"].as_str()) else { continue };
            let target: PathBuf = l.join(name);
            if e["kind"].as_str() == Some("dir") {
                stack.push((path.to_string(), target));
            } else if !target.exists() {
                match download(state, base, token, path).await {
                    Ok(b) => {
                        std::fs::write(&target, b).map_err(|e| e.to_string())?;
                        count += 1;
                    }
                    Err(e) => log.push(format!("Skipped {name}: {e}")),
                }
            }
        }
    }
    Ok(count)
}

/// Restores a saved profile on this PC. Returns what was done, line by line.
#[tauri::command]
pub async fn pc_profile_restore(state: State<'_, Arc<AppState>>, device_id: String, restore_files: bool) -> Result<Vec<String>, String> {
    if device_id.is_empty() || device_id.contains(['/', '\\', '.']) {
        return Err("Choose a saved PC".into());
    }
    let (base, token) = crate::media_endpoint(&state).await?;
    let root = format!("/Backups/{device_id}/{FOLDER}");
    let profile: Profile = serde_json::from_slice(&download(&state, &base, &token, &format!("{root}/profile.json")).await?).map_err(|e| e.to_string())?;
    let tmp = std::env::temp_dir().join("feather-pc-restore");
    let _ = std::fs::create_dir_all(&tmp);
    let mut log = Vec::new();

    for name in &profile.files {
        let Ok(bytes) = download(&state, &base, &token, &format!("{root}/{name}")).await else { continue };
        let path = tmp.join(name.replace('/', "-"));
        if std::fs::write(&path, &bytes).is_err() {
            continue;
        }
        if name == "explorer.reg" {
            log.push(if run("reg", &["import", &path.display().to_string()]).is_some() { "Explorer settings restored".into() } else { "Explorer settings couldn't be restored".into() });
        } else if name.starts_with("wifi/") {
            let ok = run("netsh", &["wlan", "add", "profile", &format!("filename={}", path.display()), "user=current"]).is_some();
            log.push(format!("Wi-Fi {}: {}", name.trim_start_matches("wifi/").trim_end_matches(".xml"), if ok { "added" } else { "couldn't be added" }));
        }
    }
    for d in &profile.drives {
        let ok = run("net", &["use", &d.letter, &d.remote, "/persistent:yes"]).is_some();
        log.push(format!("Drive {} → {}: {}", d.letter, d.remote, if ok { "mapped" } else { "couldn't be mapped (sign in to it once, then try again)" }));
    }
    if !profile.printers.is_empty() {
        log.push(format!("Printers to add again (Settings → Printers): {}", profile.printers.join(", ")));
    }
    let apps_file = tmp.join("apps.json");
    if apps_file.exists() {
        // A visible window, so you can watch the apps install (it takes a while).
        let _ = Command::new("cmd")
            .args(["/c", "start", "Feather: reinstalling your apps", "winget", "import", "-i", &apps_file.display().to_string(), "--accept-package-agreements", "--accept-source-agreements", "--ignore-unavailable"])
            .spawn();
        log.push(format!("Reinstalling {} apps in a separate window", profile.apps));
    }
    if restore_files {
        for f in &profile.watch_folders {
            let (Some(local), Some(target)) = (f["localPath"].as_str(), f["targetFolder"].as_str()) else { continue };
            match restore_folder(&state, &base, &token, &format!("/Backups/{device_id}/{target}"), Path::new(local), &mut log).await {
                Ok(n) => log.push(format!("{local}: {n} file(s) copied back")),
                Err(e) => log.push(format!("{local}: {e}")),
            }
        }
    }
    Ok(log)
}
