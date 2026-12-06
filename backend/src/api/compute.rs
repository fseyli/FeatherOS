//! Compute & Virtualization API (M8): KVM/libvirt VMs, PCI GPU/IOMMU manager, and systemd-sysext modules.

use std::net::SocketAddr;

use axum::{
    Json,
    extract::{ConnectInfo, Path, State},
};
use feather_core::{
    protocol::Op,
    virt::{VirtHostStatus, VmSpec, valid_vm_name, validate_vm_spec},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    auth::AuthUser,
    db,
    error::{ApiResult, AppError},
    state::AppState,
    sys,
};

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct VmRecord {
    pub id: i64,
    pub name: String,
    pub os_label: String,
    pub vcpus: i64,
    pub memory_mb: i64,
    pub disk_gb: i64,
    pub disk_path: String,
    pub iso_path: Option<String>,
    pub firmware: String,
    pub gpu_pci: Option<String>,
    pub state: String,
    pub created_at: i64,
}

pub async fn overview(State(state): State<AppState>, _user: AuthUser) -> ApiResult<Json<Value>> {
    let host_val = sys::agent()?.action(Op::VirtProbe).await?;
    let host: VirtHostStatus =
        serde_json::from_value(host_val).map_err(|e| AppError::Internal(e.into()))?;

    let mut vms: Vec<VmRecord> = sqlx::query_as(
        "SELECT id, name, os_label, vcpus, memory_mb, disk_gb, disk_path, iso_path, firmware, gpu_pci, state, created_at
         FROM vms ORDER BY id ASC",
    )
    .fetch_all(&state.db)
    .await?;

    // Merge live virsh state when libvirt is running on Linux.
    for vm in &mut vms {
        if let Some(live) = host.live_vms.iter().find(|l| l.name == vm.name) {
            vm.state = live.state.clone();
        }
    }

    let allocated_vcpus: i64 = vms.iter().map(|v| v.vcpus).sum();
    let allocated_mem_mb: i64 = vms.iter().map(|v| v.memory_mb).sum();
    let allocated_disk_gb: i64 = vms.iter().map(|v| v.disk_gb).sum();
    let snap = state.telemetry.borrow().clone();

    Ok(Json(json!({
        "host": host,
        "vms": vms,
        "allocation": {
            "vcpusAllocated": allocated_vcpus,
            "vcpusTotal": snap.host.logical_cores,
            "memoryAllocatedMb": allocated_mem_mb,
            "memoryTotalMb": snap.memory.total / (1024 * 1024),
            "diskAllocatedGb": allocated_disk_gb,
        }
    })))
}

pub async fn create_vm(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Json(spec): Json<VmSpec>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    validate_vm_spec(&spec)?;

    let mut disk_path = format!("/DATA/VMs/{}.qcow2", spec.name);
    let mut warning = None;
    match sys::agent()?.action(Op::VirtCreate { spec: spec.clone() }).await {
        Ok(v) => {
            if let Some(p) = v.get("diskPath").and_then(Value::as_str) {
                disk_path = p.to_owned();
            }
        }
        Err(err) if err.kind == feather_core::ErrorKind::Unavailable => {
            warning = Some(err.message);
        }
        Err(err) => return Err(err.into()),
    }

    let res = sqlx::query(
        "INSERT INTO vms (name, os_label, vcpus, memory_mb, disk_gb, disk_path, iso_path, firmware, gpu_pci, state, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'stopped', ?)",
    )
    .bind(&spec.name)
    .bind(if spec.os_label.trim().is_empty() { "Linux" } else { spec.os_label.trim() })
    .bind(i64::from(spec.vcpus))
    .bind(i64::from(spec.memory_mb))
    .bind(i64::from(spec.disk_gb))
    .bind(&disk_path)
    .bind(spec.iso_path.as_deref().filter(|s| !s.is_empty()))
    .bind(&spec.firmware)
    .bind(spec.gpu_pci.as_deref().filter(|s| !s.is_empty()))
    .bind(db::now())
    .execute(&state.db)
    .await
    .map_err(|_| AppError::Conflict(format!("VM `{}` already exists", spec.name)))?;

    db::audit(&state.db, Some(&user.username), "compute.vm_created", Some(&spec.name), Some(addr.ip())).await;
    Ok(Json(json!({ "id": res.last_insert_rowid(), "diskPath": disk_path, "warning": warning })))
}

pub async fn vm_action(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Path((name, action)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    if !valid_vm_name(&name) {
        return Err(AppError::BadRequest("invalid VM name".into()));
    }
    if !matches!(action.as_str(), "start" | "shutdown" | "destroy" | "reboot") {
        return Err(AppError::BadRequest("action must be start, shutdown, destroy, or reboot".into()));
    }
    sys::agent()?.action(Op::VirtAction { name: name.clone(), action: action.clone() }).await?;
    let next_state = match action.as_str() {
        "start" | "reboot" => "running",
        _ => "stopped",
    };
    let _ = sqlx::query("UPDATE vms SET state = ? WHERE name = ?")
        .bind(next_state)
        .bind(&name)
        .execute(&state.db)
        .await;
    db::audit(&state.db, Some(&user.username), "compute.vm_action", Some(&format!("{name}:{action}")), Some(addr.ip())).await;
    Ok(Json(json!({ "ok": true, "state": next_state })))
}

pub async fn delete_vm(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Path(name): Path<String>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    if !valid_vm_name(&name) {
        return Err(AppError::BadRequest("invalid VM name".into()));
    }
    let _ = sys::agent()?
        .action(Op::VirtAction { name: name.clone(), action: "undefine".into() })
        .await;
    let res = sqlx::query("DELETE FROM vms WHERE name = ?")
        .bind(&name)
        .execute(&state.db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    db::audit(&state.db, Some(&user.username), "compute.vm_deleted", Some(&name), Some(addr.ip())).await;
    Ok(Json(json!({ "deleted": true })))
}

#[derive(Deserialize)]
pub struct ToggleSysextBody {
    enable: bool,
}

pub async fn toggle_sysext(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    user: AuthUser,
    Path(name): Path<String>,
    Json(body): Json<ToggleSysextBody>,
) -> ApiResult<Json<Value>> {
    user.require_admin()?;
    sys::agent()?.action(Op::SysextToggle { name: name.clone(), enable: body.enable }).await?;
    db::audit(
        &state.db,
        Some(&user.username),
        "compute.sysext_toggled",
        Some(&format!("{name}={}", body.enable)),
        Some(addr.ip()),
    )
    .await;
    Ok(Json(json!({ "ok": true })))
}
