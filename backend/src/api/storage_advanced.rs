//! Advanced storage lifecycle (M7):
//! - ZFS pool import discovery, safe import (`altroot=/DATA`), export, disk replace, and vdev expansion
//! - Non-ZFS storage adapters (Btrfs, ext4, XFS, mergerfs+SnapRAID) and LUKS2 data pools.

use std::net::SocketAddr;

use axum::{
    Json,
    extract::{ConnectInfo, Path, State},
};
use feather_core::{
    names::valid_device_path,
    protocol::Op,
    storage_adapters::{FormatVolumeRequest, validate_format_request},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    state::AppState,
    sys, zfs,
};

// ---------------------------------------------------------------------------
// ZFS Pool Import / Export / Replace / Expand
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ImportablePool {
    pub name: String,
    pub id: Option<String>,
    pub state: String,
}

/// Pure parser for `zpool import` discovery output.
pub fn parse_importable_pools(text: &str) -> Vec<ImportablePool> {
    let mut pools = Vec::new();
    let mut current: Option<ImportablePool> = None;

    for raw in text.lines() {
        let line = raw.trim();
        if let Some(name) = line.strip_prefix("pool:").map(str::trim)
            && !name.is_empty()
        {
            if let Some(prev) = current.take() {
                pools.push(prev);
            }
            current = Some(ImportablePool {
                name: name.to_owned(),
                id: None,
                state: "ONLINE".into(),
            });
        } else if let Some(id) = line.strip_prefix("id:").map(str::trim)
            && let Some(p) = current.as_mut()
        {
            p.id = Some(id.to_owned());
        } else if let Some(st) = line.strip_prefix("state:").map(str::trim)
            && let Some(p) = current.as_mut()
        {
            p.state = st.to_owned();
        }
    }
    if let Some(last) = current {
        pools.push(last);
    }
    pools
}

pub async fn importable_pools(_user: AuthUser) -> ApiResult<Json<Value>> {
    match sys::run("zpool", ["import"], None, sys::SHORT).await {
        Ok(out) => {
            let pools = parse_importable_pools(&out.stdout);
            Ok(Json(json!({ "available": true, "pools": pools })))
        }
        Err(AppError::Unavailable(msg)) => {
            Ok(Json(json!({ "available": false, "note": msg, "pools": [] })))
        }
        Err(err) => Err(err),
    }
}

#[derive(Deserialize)]
pub struct ImportPoolBody {
    name: String,
}

pub async fn import_pool(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(body): Json<ImportPoolBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let name = body.name.trim();
    if !zfs::valid_pool_name(name) {
        return Err(AppError::BadRequest("invalid ZFS pool name".into()));
    }
    sys::run_ok("zpool", ["import", "-f", "-o", "altroot=/DATA", name], sys::LONG).await?;
    db::audit(&state.db, Some(&user.username), "storage.pool_imported", Some(name), Some(addr.ip())).await;
    Ok(Json(json!({ "imported": name })))
}

pub async fn export_pool(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Path(name): Path<String>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    if !zfs::valid_pool_name(&name) {
        return Err(AppError::BadRequest("invalid ZFS pool name".into()));
    }
    sys::run_ok("zpool", ["export", &name], sys::LONG).await?;
    db::audit(&state.db, Some(&user.username), "storage.pool_exported", Some(&name), Some(addr.ip())).await;
    Ok(Json(json!({ "exported": name })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplaceDiskBody {
    old_device: String,
    new_device: String,
}

pub async fn replace_disk(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Path(pool): Path<String>,
    Json(body): Json<ReplaceDiskBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    if !zfs::valid_pool_name(&pool) {
        return Err(AppError::BadRequest("invalid ZFS pool name".into()));
    }
    if !valid_device_path(&body.old_device) || !valid_device_path(&body.new_device) {
        return Err(AppError::BadRequest("oldDevice and newDevice must be valid /dev/ paths".into()));
    }
    sys::run_ok("zpool", ["replace", &pool, &body.old_device, &body.new_device], sys::LONG).await?;
    db::audit(
        &state.db,
        Some(&user.username),
        "storage.pool_replace",
        Some(&format!("{pool}: {} -> {}", body.old_device, body.new_device)),
        Some(addr.ip()),
    )
    .await;
    Ok(Json(json!({ "replaced": true })))
}

#[derive(Deserialize)]
pub struct ExpandPoolBody {
    layout: Option<String>,
    devices: Vec<String>,
}

pub async fn expand_pool(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Path(pool): Path<String>,
    Json(body): Json<ExpandPoolBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    if !zfs::valid_pool_name(&pool) {
        return Err(AppError::BadRequest("invalid ZFS pool name".into()));
    }
    if body.devices.is_empty() || !body.devices.iter().all(|d| valid_device_path(d)) {
        return Err(AppError::BadRequest("provide valid /dev/ block device paths".into()));
    }
    let mut args = vec!["add".to_owned(), "-f".to_owned(), pool.clone()];
    if let Some(layout) = body.layout.as_deref().filter(|l| !l.is_empty() && *l != "stripe") {
        if !matches!(layout, "mirror" | "raidz" | "raidz1" | "raidz2" | "raidz3" | "spare" | "cache" | "log") {
            return Err(AppError::BadRequest("invalid vdev layout".into()));
        }
        args.push(layout.to_owned());
    }
    args.extend(body.devices.iter().cloned());
    sys::run_ok("zpool", &args, sys::LONG).await?;
    db::audit(&state.db, Some(&user.username), "storage.pool_expanded", Some(&pool), Some(addr.ip())).await;
    Ok(Json(json!({ "expanded": pool })))
}

// ---------------------------------------------------------------------------
// Non-ZFS Storage Adapters & LUKS2 Data Volumes
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ManagedVolume {
    pub id: i64,
    pub name: String,
    pub adapter: String,
    pub device_or_sources: String,
    pub mount_point: String,
    pub encrypted: bool,
    pub luks_locked: bool,
    pub created_at: i64,
}

pub async fn list_volumes(State(state): State<AppState>, _user: AuthUser) -> ApiResult<Json<Value>> {
    let volumes: Vec<ManagedVolume> = sqlx::query_as(
        "SELECT id, name, adapter, device_or_sources, mount_point,
                encrypted != 0 AS encrypted, luks_locked != 0 AS luks_locked, created_at
         FROM storage_volumes ORDER BY id ASC",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!({ "volumes": volumes })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateVolumeBody {
    name: String,
    adapter: String,
    devices: Vec<String>,
    parity_device: Option<String>,
    #[serde(default)]
    encrypt_luks2: bool,
    luks_passphrase: Option<String>,
}

pub async fn create_volume(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(body): Json<CreateVolumeBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let req = FormatVolumeRequest {
        name: body.name.trim().to_owned(),
        adapter: body.adapter.clone(),
        devices: body.devices.clone(),
        parity_device: body.parity_device.clone(),
    };
    let mount_point = validate_format_request(&req)?;

    let mut warning = None;
    let mut format_req = req.clone();
    if body.encrypt_luks2 {
        if body.adapter == "mergerfs" || body.devices.len() != 1 {
            return Err(AppError::BadRequest("LUKS2 encryption requires a single block device".into()));
        }
        let pass = body.luks_passphrase.as_deref().unwrap_or("");
        if pass.len() < 10 {
            return Err(AppError::BadRequest("LUKS2 passphrase must be at least 10 characters".into()));
        }
        match sys::agent()?
            .action(Op::LuksDataFormat {
                name: req.name.clone(),
                device: body.devices[0].clone(),
                passphrase: pass.to_owned(),
            })
            .await
        {
            Ok(v) => {
                if let Some(mapper) = v.get("mapper").and_then(Value::as_str) {
                    format_req.devices = vec![mapper.to_owned()];
                }
            }
            Err(err) if err.kind == feather_core::ErrorKind::Unavailable => {
                warning = Some(err.message);
            }
            Err(err) => return Err(err.into()),
        }
    }

    if warning.is_none() {
        match sys::agent()?.action(Op::StorageAdapterFormat { request: format_req }).await {
            Ok(_) => {}
            Err(err) if err.kind == feather_core::ErrorKind::Unavailable => {
                warning = Some(err.message);
            }
            Err(err) => return Err(err.into()),
        }
    }

    let sources = body.devices.join(", ");
    let res = sqlx::query(
        "INSERT INTO storage_volumes (name, adapter, device_or_sources, mount_point, encrypted, luks_locked, created_at)
         VALUES (?, ?, ?, ?, ?, 0, ?)",
    )
    .bind(&req.name)
    .bind(&req.adapter)
    .bind(&sources)
    .bind(&mount_point)
    .bind(i64::from(body.encrypt_luks2))
    .bind(db::now())
    .execute(&state.db)
    .await
    .map_err(|_| AppError::Conflict(format!("volume `{}` already exists", req.name)))?;

    db::audit(&state.db, Some(&user.username), "storage.volume_created", Some(&req.name), Some(addr.ip())).await;
    Ok(Json(json!({
        "id": res.last_insert_rowid(),
        "mountPoint": mount_point,
        "warning": warning,
    })))
}

#[derive(Deserialize)]
pub struct UnlockVolumeBody {
    passphrase: String,
}

pub async fn unlock_volume(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
    Json(body): Json<UnlockVolumeBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let row: Option<(String, String, i64)> =
        sqlx::query_as("SELECT name, device_or_sources, encrypted FROM storage_volumes WHERE id = ?")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
    let Some((name, device, encrypted)) = row else {
        return Err(AppError::NotFound);
    };
    if encrypted == 0 {
        return Err(AppError::BadRequest("volume is not LUKS2 encrypted".into()));
    }
    sys::agent()?
        .action(Op::LuksDataUnlock { name, device, passphrase: body.passphrase })
        .await?;
    sqlx::query("UPDATE storage_volumes SET luks_locked = 0 WHERE id = ?")
        .bind(id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "unlocked": true })))
}

pub async fn lock_volume(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let row: Option<(String, i64)> =
        sqlx::query_as("SELECT name, encrypted FROM storage_volumes WHERE id = ?")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
    let Some((name, encrypted)) = row else {
        return Err(AppError::NotFound);
    };
    if encrypted == 0 {
        return Err(AppError::BadRequest("volume is not LUKS2 encrypted".into()));
    }
    sys::agent()?.action(Op::LuksDataLock { name }).await?;
    sqlx::query("UPDATE storage_volumes SET luks_locked = 1 WHERE id = ?")
        .bind(id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "locked": true })))
}

pub async fn delete_volume(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    let res = sqlx::query("DELETE FROM storage_volumes WHERE id = ?")
        .bind(id)
        .execute(&state.db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    db::audit(&state.db, Some(&user.username), "storage.volume_deleted", Some(&id.to_string()), Some(addr.ip())).await;
    Ok(Json(json!({ "deleted": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_zpool_import_output() {
        let out = "\
   pool: archive
     id: 1234567890123456789
  state: ONLINE
 action: The pool can be imported using its name or numeric identifier.

   pool: media
     id: 9876543210987654321
  state: DEGRADED
";
        let parsed = parse_importable_pools(out);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].name, "archive");
        assert_eq!(parsed[0].state, "ONLINE");
        assert_eq!(parsed[1].name, "media");
        assert_eq!(parsed[1].state, "DEGRADED");
    }
}
