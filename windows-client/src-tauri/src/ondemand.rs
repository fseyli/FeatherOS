//! Files on demand: your server's files in a "Feather" folder in Explorer,
//! like OneDrive. Every file is listed with its real size but takes no space
//! until it's opened; then Windows asks us for the bytes and we fetch them
//! from the server (by byte range, so big videos can start right away).
//! Explorer's "Always keep on this device" and "Free up space" work too, and
//! Storage Sense can free space when the disk runs low.
//!
//! The folder is a read-only view: add or change files through the Feather
//! drive or the Files app, so nothing written here is lost by not syncing.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use tauri::State;

use crate::AppState;

#[derive(Clone)]
struct Ctx {
    base: String,
    token: String,
    http: reqwest::Client,
    rt: tokio::runtime::Handle,
}

static CTX: OnceLock<Mutex<Option<Ctx>>> = OnceLock::new();

fn ctx() -> Option<Ctx> {
    CTX.get_or_init(|| Mutex::new(None)).lock().ok()?.clone()
}

pub fn root_path() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("C:\\")).join("Feather")
}

fn marker() -> PathBuf {
    dirs::config_dir().unwrap_or_default().join("Feather").join("files-on-demand.on")
}

pub fn enabled() -> bool {
    marker().exists()
}

/// Unix seconds to Windows FILETIME (100 ns since 1601).
fn filetime(unix: i64) -> i64 {
    (unix + 11_644_473_600) * 10_000_000
}

#[cfg(windows)]
mod cf {
    use super::*;
    use windows::Win32::Foundation::{NTSTATUS, STATUS_SUCCESS, STATUS_UNSUCCESSFUL};
    use windows::Win32::Storage::CloudFilters::*;
    use windows::Win32::Storage::FileSystem::FILE_BASIC_INFO;
    use windows::core::{GUID, HSTRING, PCWSTR};

    const PROVIDER_ID: GUID = GUID::from_u128(0x5f3e7a2c_9d41_4b8e_a6c3_2f1e0b7d8c94);
    static KEY: Mutex<Option<i64>> = Mutex::new(None);

    pub fn register(root: &Path) -> Result<(), String> {
        std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
        let name = HSTRING::from("Feather");
        let version = HSTRING::from("1.0");
        let identity = b"feather-files";
        let reg = CF_SYNC_REGISTRATION {
            StructSize: std::mem::size_of::<CF_SYNC_REGISTRATION>() as u32,
            ProviderName: PCWSTR(name.as_ptr()),
            ProviderVersion: PCWSTR(version.as_ptr()),
            SyncRootIdentity: identity.as_ptr().cast(),
            SyncRootIdentityLength: identity.len() as u32,
            FileIdentity: std::ptr::null(),
            FileIdentityLength: 0,
            ProviderId: PROVIDER_ID,
        };
        let policies = CF_SYNC_POLICIES {
            StructSize: std::mem::size_of::<CF_SYNC_POLICIES>() as u32,
            Hydration: CF_HYDRATION_POLICY { Primary: CF_HYDRATION_POLICY_PROGRESSIVE, Modifier: CF_HYDRATION_POLICY_MODIFIER_NONE },
            Population: CF_POPULATION_POLICY { Primary: CF_POPULATION_POLICY_ALWAYS_FULL, Modifier: CF_POPULATION_POLICY_MODIFIER_NONE },
            InSync: CF_INSYNC_POLICY_NONE,
            HardLink: CF_HARDLINK_POLICY_NONE,
            PlaceholderManagement: CF_PLACEHOLDER_MANAGEMENT_POLICY_DEFAULT,
        };
        unsafe { CfRegisterSyncRoot(&HSTRING::from(root.as_os_str()), &reg, &policies, CF_REGISTER_FLAG_UPDATE) }.map_err(|e| format!("Windows refused the Feather folder: {e}"))
    }

    pub fn connect(root: &Path) -> Result<(), String> {
        let mut key = KEY.lock().unwrap_or_else(|e| e.into_inner());
        if key.is_some() {
            return Ok(());
        }
        let table = [
            CF_CALLBACK_REGISTRATION { Type: CF_CALLBACK_TYPE_FETCH_DATA, Callback: Some(on_fetch) },
            CF_CALLBACK_REGISTRATION { Type: CF_CALLBACK_TYPE_NONE, Callback: None },
        ];
        let k = unsafe { CfConnectSyncRoot(&HSTRING::from(root.as_os_str()), table.as_ptr(), None, CF_CONNECT_FLAG_NONE) }.map_err(|e| e.to_string())?;
        *key = Some(k.0);
        Ok(())
    }

    pub fn disconnect_and_unregister(root: &Path) {
        if let Some(k) = KEY.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = unsafe { CfDisconnectSyncRoot(CF_CONNECTION_KEY(k)) };
        }
        let _ = unsafe { CfUnregisterSyncRoot(&HSTRING::from(root.as_os_str())) };
    }

    /// One placeholder per server entry that isn't here yet.
    pub fn create(dir: &Path, entries: &[(String, String, bool, u64, i64)]) -> usize {
        let names: Vec<HSTRING> = entries.iter().map(|e| HSTRING::from(e.0.as_str())).collect();
        let ids: Vec<Vec<u8>> = entries.iter().map(|e| e.1.as_bytes().to_vec()).collect();
        let mut infos: Vec<CF_PLACEHOLDER_CREATE_INFO> = entries
            .iter()
            .enumerate()
            .map(|(i, (_, _, is_dir, size, mtime))| {
                let t = filetime(*mtime);
                CF_PLACEHOLDER_CREATE_INFO {
                    RelativeFileName: PCWSTR(names[i].as_ptr()),
                    FsMetadata: CF_FS_METADATA {
                        BasicInfo: FILE_BASIC_INFO {
                            CreationTime: t,
                            LastAccessTime: t,
                            LastWriteTime: t,
                            ChangeTime: t,
                            // Folders, or read-only files (changes go through the Feather drive).
                            FileAttributes: if *is_dir { 0x10 } else { 0x01 },
                        },
                        FileSize: if *is_dir { 0 } else { *size as i64 },
                    },
                    FileIdentity: ids[i].as_ptr().cast(),
                    FileIdentityLength: ids[i].len() as u32,
                    Flags: if *is_dir {
                        CF_PLACEHOLDER_CREATE_FLAG_MARK_IN_SYNC | CF_PLACEHOLDER_CREATE_FLAG_DISABLE_ON_DEMAND_POPULATION
                    } else {
                        CF_PLACEHOLDER_CREATE_FLAG_MARK_IN_SYNC
                    },
                    Result: Default::default(),
                    CreateUsn: 0,
                }
            })
            .collect();
        if infos.is_empty() {
            return 0;
        }
        let mut done = 0u32;
        let _ = unsafe { CfCreatePlaceholders(&HSTRING::from(dir.as_os_str()), &mut infos, CF_CREATE_FLAG_NONE, Some(&mut done)) };
        done as usize
    }

    fn transfer(info: &CF_CALLBACK_INFO, status: NTSTATUS, buf: *const core::ffi::c_void, offset: i64, length: i64) {
        let op = CF_OPERATION_INFO {
            StructSize: std::mem::size_of::<CF_OPERATION_INFO>() as u32,
            Type: CF_OPERATION_TYPE_TRANSFER_DATA,
            ConnectionKey: info.ConnectionKey,
            TransferKey: info.TransferKey,
            CorrelationVector: info.CorrelationVector,
            SyncStatus: std::ptr::null(),
            RequestKey: info.RequestKey,
        };
        let mut params = CF_OPERATION_PARAMETERS {
            ParamSize: std::mem::size_of::<CF_OPERATION_PARAMETERS>() as u32,
            Anonymous: CF_OPERATION_PARAMETERS_0 {
                TransferData: CF_OPERATION_PARAMETERS_0_0 { Flags: CF_OPERATION_TRANSFER_DATA_FLAG_NONE, CompletionStatus: status, Buffer: buf, Offset: offset, Length: length },
            },
        };
        let _ = unsafe { CfExecute(&op, &mut params) };
    }

    /// Windows needs bytes of a file: fetch that range from the server.
    unsafe extern "system" fn on_fetch(info: *const CF_CALLBACK_INFO, params: *const CF_CALLBACK_PARAMETERS) {
        let (info, fetch) = unsafe { (&*info, (*params).Anonymous.FetchData) };
        let path = unsafe { std::slice::from_raw_parts(info.FileIdentity.cast::<u8>(), info.FileIdentityLength as usize) };
        let path = String::from_utf8_lossy(path).into_owned();
        let size = info.FileSize;
        let start = fetch.RequiredFileOffset;
        let end = (fetch.RequiredFileOffset + fetch.RequiredLength).min(size);
        let Some(c) = ctx() else {
            transfer(info, STATUS_UNSUCCESSFUL, std::ptr::null(), start, fetch.RequiredLength);
            return;
        };
        // 4 MB pieces; every piece but the last is a multiple of 4 KB, as Windows requires.
        const PIECE: i64 = 4 * 1024 * 1024;
        let mut at = start;
        while at < end {
            let want = PIECE.min(end - at);
            let got = c.rt.block_on(super::fetch_range(&c, &path, at as u64, (at + want - 1) as u64));
            match got {
                Ok(bytes) if !bytes.is_empty() => {
                    transfer(info, STATUS_SUCCESS, bytes.as_ptr().cast(), at, bytes.len() as i64);
                    at += bytes.len() as i64;
                }
                _ => {
                    transfer(info, STATUS_UNSUCCESSFUL, std::ptr::null(), at, end - at);
                    return;
                }
            }
        }
    }
}

async fn fetch_range(c: &Ctx, path: &str, from: u64, to: u64) -> Result<Vec<u8>, String> {
    let url = reqwest::Url::parse_with_params(&format!("{}/api/v1/files/download", c.base), &[("path", path)]).map_err(|e| e.to_string())?;
    let r = c.http.get(url).bearer_auth(&c.token).header("Range", format!("bytes={from}-{to}")).send().await.map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        return Err(format!("HTTP {}", r.status()));
    }
    Ok(r.bytes().await.map_err(|e| e.to_string())?.to_vec())
}

async fn list(c: &Ctx, path: &str) -> Result<Vec<(String, String, bool, u64, i64)>, String> {
    let url = reqwest::Url::parse_with_params(&format!("{}/api/v1/files/list", c.base), &[("path", path)]).map_err(|e| e.to_string())?;
    let v: serde_json::Value = c.http.get(url).bearer_auth(&c.token).send().await.map_err(|e| e.to_string())?.json().await.map_err(|e| e.to_string())?;
    Ok(v["entries"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|e| {
            let name = e["name"].as_str()?.to_string();
            if name.starts_with('.') {
                return None;
            }
            Some((name, e["path"].as_str()?.to_string(), e["kind"].as_str() == Some("dir"), e["size"].as_u64().unwrap_or(0), e["modified"].as_i64().unwrap_or(0)))
        })
        .collect())
}

/// Adds placeholders for everything on the server that isn't here yet
/// (up to 200,000 entries). Returns how many were added.
async fn populate(c: &Ctx, root: &Path) -> Result<usize, String> {
    let mut added = 0;
    let mut seen = 0;
    let mut stack = vec![(String::from("/"), root.to_path_buf())];
    while let Some((remote, local)) = stack.pop() {
        let entries = list(c, &remote).await?;
        seen += entries.len();
        let missing: Vec<_> = entries.iter().filter(|e| !local.join(&e.0).exists()).cloned().collect();
        #[cfg(windows)]
        {
            added += cf::create(&local, &missing);
        }
        #[cfg(not(windows))]
        let _ = missing;
        for e in entries.into_iter().filter(|e| e.2) {
            stack.push((e.1, local.join(&e.0)));
        }
        if seen > 200_000 {
            break;
        }
    }
    Ok(added)
}

async fn start(state: &Arc<AppState>) -> Result<usize, String> {
    let (base, token) = crate::media_endpoint(state).await?;
    let c = Ctx { base, token, http: state.http.clone(), rt: tokio::runtime::Handle::current() };
    *CTX.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(|e| e.into_inner()) = Some(c.clone());
    let root = root_path();
    #[cfg(windows)]
    {
        cf::register(&root)?;
        cf::connect(&root)?;
    }
    populate(&c, &root).await
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    enabled: bool,
    folder: String,
    added: Option<usize>,
}

#[tauri::command]
pub async fn ondemand_status() -> Result<Status, String> {
    Ok(Status { enabled: enabled(), folder: root_path().display().to_string(), added: None })
}

/// Turns files on demand on (register, connect, list the server) or off.
#[tauri::command]
pub async fn ondemand_set(state: State<'_, Arc<AppState>>, on: bool) -> Result<Status, String> {
    let root = root_path();
    if on {
        let added = start(&state).await?;
        if let Some(p) = marker().parent() {
            let _ = std::fs::create_dir_all(p);
        }
        let _ = std::fs::write(marker(), b"on");
        Ok(Status { enabled: true, folder: root.display().to_string(), added: Some(added) })
    } else {
        #[cfg(windows)]
        cf::disconnect_and_unregister(&root);
        let _ = std::fs::remove_file(marker());
        Ok(Status { enabled: false, folder: root.display().to_string(), added: None })
    }
}

/// At start-up, and every 15 minutes: reconnect and add new server files.
pub fn spawn(state: Arc<AppState>) {
    tauri::async_runtime::spawn(async move {
        loop {
            if enabled() {
                let _ = start(&state).await;
            }
            tokio::time::sleep(std::time::Duration::from_secs(900)).await;
        }
    });
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// Real Windows test against a running server (not run by default):
    /// FEATHER_TEST_BASE, FEATHER_TEST_TOKEN, FEATHER_TEST_FILE (a server path)
    /// cargo test ondemand -- --ignored --nocapture
    #[test]
    #[ignore]
    fn placeholders_hydrate_from_the_server() {
        let base = std::env::var("FEATHER_TEST_BASE").unwrap();
        let token = std::env::var("FEATHER_TEST_TOKEN").unwrap();
        let file = std::env::var("FEATHER_TEST_FILE").unwrap();
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let c = Ctx { base, token, http: reqwest::Client::new(), rt: rt.handle().clone() };
        *CTX.get_or_init(|| Mutex::new(None)).lock().unwrap() = Some(c.clone());
        // Clean up folders left by an earlier, failed run.
        for e in std::fs::read_dir(std::env::temp_dir()).unwrap().flatten() {
            if e.file_name().to_string_lossy().starts_with("feather-ondemand-test-") {
                cf::disconnect_and_unregister(&e.path());
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
        let root = std::env::temp_dir().join(format!("feather-ondemand-test-{}", std::process::id()));
        cf::register(&root).unwrap();
        cf::connect(&root).unwrap();
        let added = rt.block_on(populate(&c, &root)).unwrap();
        println!("placeholders added: {added}");
        let local = root.join(file.trim_start_matches('/').replace('/', "\\"));
        let meta = std::fs::metadata(&local).map_err(|e| format!("{e:?} raw={:?}", e.raw_os_error())).unwrap();
        println!("placeholder {} reports {} bytes", local.display(), meta.len());
        // Reading it makes Windows call on_fetch, which downloads the bytes.
        let bytes = std::fs::read(&local).map_err(|e| format!("{e:?} raw={:?}", e.raw_os_error())).unwrap();
        let server = rt.block_on(fetch_range(&c, &file, 0, meta.len().saturating_sub(1))).unwrap();
        println!("read {} bytes; same as the server: {}", bytes.len(), bytes == server);
        assert_eq!(bytes.len() as u64, meta.len());
        assert_eq!(bytes, server);
        cf::disconnect_and_unregister(&root);
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// Opens the Feather folder in Explorer.
#[tauri::command]
pub fn ondemand_open() -> Result<(), String> {
    open::that(root_path()).map_err(|e| e.to_string())
}
