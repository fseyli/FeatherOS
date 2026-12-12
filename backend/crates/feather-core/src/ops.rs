//! The executor behind every [`Op`]: used by `feather-agent` for socket
//! clients and in-process by the web service in embedded mode.

use std::{path::PathBuf, sync::Arc, time::Duration};

use serde_json::json;
use tokio::sync::mpsc;

use crate::{
    CoreError, PROTOCOL_VERSION, backup, exec, firewall, networkd,
    policy::{self, SystemView},
    power, power_sensors,
    protocol::{Event, Op, PowerAction},
    self_update, shares, storage_adapters, updates, virt, wireguard,
};

/// Where the executor may act.
pub struct Context {
    /// Shares must point inside this folder (the file manager root).
    pub share_root: PathBuf,
    /// Private state (network backups).
    pub state_dir: PathBuf,
    pub system: Box<dyn SystemView + Send + Sync>,
}

impl Context {
    pub fn host(share_root: PathBuf, state_dir: PathBuf) -> Arc<Self> {
        Arc::new(Self { share_root, state_dir, system: Box::new(policy::HostSystem) })
    }
}

/// Longest a captured `run` may take.
pub const MAX_RUN: Duration = Duration::from_secs(600);

/// Execute one operation, sending its events to `tx`. Always ends with exactly
/// one final event. `Op::Terminal` is not handled here (see [`crate::pty`]).
pub async fn execute(op: Op, ctx: Arc<Context>, tx: mpsc::Sender<Event>) {
    let result = dispatch(op, &ctx, &tx).await;
    let final_event = match result {
        Ok(event) => event,
        Err(error) => Event::Error { error },
    };
    let _ = tx.send(final_event).await;
}

fn checked(ctx: &Context, program: &str, args: &[String]) -> Result<(), CoreError> {
    policy::check(program, args, ctx.system.as_ref()).map_err(CoreError::forbidden)
}

async fn dispatch(op: Op, ctx: &Context, tx: &mpsc::Sender<Event>) -> Result<Event, CoreError> {
    match op {
        Op::Ping => Ok(Event::Value { value: json!({ "version": PROTOCOL_VERSION, "agent": env!("CARGO_PKG_VERSION") }) }),
        Op::Run { program, args, stdin, timeout_secs } => {
            checked(ctx, &program, &args)?;
            let timeout = Duration::from_secs(timeout_secs).min(MAX_RUN);
            let out = exec::run(&program, &args, stdin.as_deref(), timeout).await?;
            Ok(Event::Output { code: out.code, stdout: out.stdout, stderr: out.stderr })
        }
        Op::Stream { program, args } => {
            checked(ctx, &program, &args)?;
            let code = exec::stream(&program, &args, tx).await?;
            Ok(Event::Exit { code })
        }
        Op::ApplyShares { shares } => {
            let available: Vec<_> = shares.into_iter().filter(|s| {
                crate::volumes::require(std::path::Path::new(&s.path),false).is_ok()
            }).collect();
            let warnings = shares::apply(&available, &ctx.share_root).await?;
            Ok(Event::Value { value: json!({ "warnings": warnings }) })
        }
        Op::NetworkApply { iface, config } => {
            networkd::apply(&ctx.state_dir, &iface, &config).await?;
            Ok(Event::Ok)
        }
        Op::NetworkRestore { iface } => {
            networkd::restore(&ctx.state_dir, &iface).await?;
            Ok(Event::Ok)
        }
        Op::NetworkCommit { iface } => {
            networkd::commit(&ctx.state_dir, &iface).await?;
            Ok(Event::Ok)
        }
        Op::WireguardAdd { name, config } => {
            wireguard::add(&name, &config).await?;
            Ok(Event::Ok)
        }
        Op::WireguardRemove { name } => {
            wireguard::remove(&name).await?;
            Ok(Event::Ok)
        }
        Op::Power { action } => {
            if cfg!(not(target_os = "linux")) {
                return Err(CoreError::unavailable("power controls are only available on Linux"));
            }
            let verb = match action {
                PowerAction::Reboot => "reboot",
                PowerAction::Poweroff => "poweroff",
            };
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(2)).await;
                if let Err(err) = exec::run("systemctl", &[verb.to_string()], None, Duration::from_secs(15)).await {
                    tracing::error!(error = %err, "power action failed");
                }
            });
            Ok(Event::Ok)
        }
        Op::PowerProbe => {
            let cap = power::probe();
            let value = serde_json::to_value(cap).map_err(|e| CoreError::internal(e.to_string()))?;
            Ok(Event::Value { value })
        }
        Op::PowerProfileApply { config } => {
            if cfg!(not(target_os = "linux")) {
                return Err(CoreError::unavailable("power profile configuration requires Linux"));
            }
            let report = power::apply_to_root(std::path::Path::new("/"), &config, true).await?;
            let value = serde_json::to_value(report).map_err(|e| CoreError::internal(e.to_string()))?;
            Ok(Event::Value { value })
        }
        Op::FirewallApply { config } => {
            firewall::apply(&ctx.state_dir, &config).await?;
            Ok(Event::Ok)
        }
        Op::FirewallRestore => {
            firewall::restore(&ctx.state_dir).await?;
            Ok(Event::Ok)
        }
        Op::FirewallCommit => {
            firewall::commit(&ctx.state_dir).await?;
            Ok(Event::Ok)
        }
        Op::ListSockets => {
            let sockets = firewall::list_listening_sockets().await?;
            let value = serde_json::to_value(sockets).map_err(|e| CoreError::internal(e.to_string()))?;
            Ok(Event::Value { value })
        }
        Op::RaucStatus => {
            let status = updates::probe_rauc_status().await;
            let value = serde_json::to_value(status).map_err(|e| CoreError::internal(e.to_string()))?;
            Ok(Event::Value { value })
        }
        Op::RaucInstall { bundle } => {
            let code = updates::rauc_install_stream(&bundle, tx).await?;
            Ok(Event::Exit { code })
        }
        Op::RaucMark { action, slot } => {
            updates::rauc_mark(&action, &slot).await?;
            Ok(Event::Ok)
        }
        Op::FeatherUpdateStatus => {
            let status = self_update::probe_host_status().await;
            let value = serde_json::to_value(status).map_err(|e| CoreError::internal(e.to_string()))?;
            Ok(Event::Value { value })
        }
        Op::FeatherSelfUpdate { archive_path, expected_sha256, target_version } => {
            let code = self_update::install_archive_stream(
                &archive_path,
                expected_sha256.as_deref(),
                &target_version,
                tx,
            )
            .await?;
            Ok(Event::Exit { code })
        }
        Op::FeatherRollback => {
            let code = self_update::rollback_stream(tx).await?;
            Ok(Event::Exit { code })
        }
        Op::RescueHealthCheck { mark_good } => {
            let report = updates::run_rescue_health_check(mark_good).await;
            let value = serde_json::to_value(report).map_err(|e| CoreError::internal(e.to_string()))?;
            Ok(Event::Value { value })
        }
        Op::RecoveryResetNetwork => {
            let removed = updates::reset_network_to_dhcp().await?;
            Ok(Event::Value { value: json!({ "removed": removed }) })
        }
        Op::RecoverySupportBundle => {
            let bundle = updates::build_support_bundle().await;
            Ok(Event::Value { value: json!({ "bundle": bundle }) })
        }
        Op::AppCheckpoint {stack,restore} => {
            if !cfg!(target_os="linux") {return Err(CoreError::unavailable("checkpoints require Linux"))}
            let data = ctx.share_root.join("AppData").join(&stack);
            crate::volumes::require(&data,true).map_err(|err|CoreError::unavailable(err.to_string()))?;
            let out=tokio::process::Command::new("/usr/bin/python3")
                .args(["-I","-c",include_str!("checkpoint.py")]).arg(&ctx.state_dir)
                .arg(stack).arg(if restore {"restore"} else {"save"})
                .kill_on_drop(true).output().await.map_err(|err| CoreError::internal(err.to_string()))?;
            if !out.status.success() {
                tracing::warn!("application checkpoint failed: {}",String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("unknown"));
                return Err(CoreError::internal("Could not verify an exclusive application data checkpoint"));
            }
            let value = serde_json::from_slice(&out.stdout).map_err(|e|CoreError::internal(e.to_string()))?;
            Ok(Event::Value {value})
        }
        Op::BackupInit { key_id, kind, target, password } => {
            let msg = backup::init_repo(&ctx.state_dir, &key_id, &kind, &target, &password).await?;
            Ok(Event::Value { value: json!({ "message": msg }) })
        }
        Op::BackupRun { key_id, kind, target, sources, app_aware, keep_daily, keep_weekly, keep_monthly } => {
            backup::validate_source_paths(&sources)?;
            for source in &sources {
                crate::volumes::require(std::path::Path::new(source),true)
                    .map_err(|e|CoreError::unavailable(e.to_string()))?;
            }
            let job = json!({"op":"backup", "kind":kind, "sources":sources, "app":app_aware,
                "keep":[keep_daily.min(365),keep_weekly.min(104),keep_monthly.min(120)]});
            let value = backup::recover(&ctx.state_dir, &key_id, &kind, &target, job).await?;
            Ok(Event::Value { value })
        }
        Op::BackupVerify { key_id, kind, target, subset_percent } => {
            let code = backup::verify_repo_stream(&ctx.state_dir, &key_id, &kind, &target, subset_percent, tx).await?;
            Ok(Event::Exit { code })
        }
        Op::BackupSnapshots { key_id, kind, target } => {
            let snaps = backup::list_snapshots(&ctx.state_dir, &key_id, &kind, &target).await?;
            let value = serde_json::to_value(snaps).map_err(|e| CoreError::internal(e.to_string()))?;
            Ok(Event::Value { value })
        }
        Op::BackupRestore { key_id, kind, target, snapshot_id, target_dir, is_drill, cursor } => {
            if is_drill {
                backup::validate_snapshot_id(&snapshot_id)?;
                if snapshot_id == "latest" { return Err(CoreError::bad("drill needs an exact snapshot")); }
                let job = json!({"op":"drill", "kind":kind, "snapshot":snapshot_id, "cursor":cursor});
                let value = backup::recover(&ctx.state_dir, &key_id, &kind, &target, job).await?;
                return Ok(Event::Value { value });
            }
            let code = backup::restore_snapshot_stream(
                &ctx.state_dir,
                &key_id,
                &kind,
                &target,
                &snapshot_id,
                &target_dir,
                tx,
            )
            .await?;
            Ok(Event::Exit { code })
        }
        Op::GrabAndGoPrepare { uuid } => {
            let at = crate::grab::prepare(&uuid).await?;
            Ok(Event::Value { value: json!({ "mountPoint": at }) })
        }
        Op::GrabAndGoEject { uuid } => {
            crate::grab::eject(&uuid).await?;
            Ok(Event::Ok)
        }
        Op::BootReport => {
            let report = crate::boot_report::probe_host().await;
            let value = serde_json::to_value(report).map_err(|e| CoreError::internal(e.to_string()))?;
            Ok(Event::Value { value })
        }
        Op::PowerSensorsProbe => {
            let report = power_sensors::probe_host().await;
            let value = serde_json::to_value(report).map_err(|e| CoreError::internal(e.to_string()))?;
            Ok(Event::Value { value })
        }
        Op::StorageAdapterFormat { request } => {
            let mount_point = storage_adapters::format_and_mount(&request).await?;
            if ctx.state_dir == std::path::Path::new("/var/lib/feather-agent") {
                crate::volumes::refresh(false).await.map_err(|e| CoreError::internal(e.to_string()))?;
            }
            Ok(Event::Value { value: json!({ "mountPoint": mount_point }) })
        }
        Op::LuksDataFormat { name, device, passphrase } => {
            let mapper = storage_adapters::luks_data_format(&name, &device, &passphrase).await?;
            Ok(Event::Value { value: json!({ "mapper": mapper }) })
        }
        Op::LuksDataUnlock { name, device, passphrase } => {
            let mapper = storage_adapters::luks_data_unlock(&name, &device, &passphrase).await?;
            Ok(Event::Value { value: json!({ "mapper": mapper }) })
        }
        Op::LuksDataLock { name } => {
            storage_adapters::luks_data_lock(&name).await?;
            Ok(Event::Ok)
        }
        Op::VirtProbe => {
            let status = virt::probe_host().await;
            let value = serde_json::to_value(status).map_err(|e| CoreError::internal(e.to_string()))?;
            Ok(Event::Value { value })
        }
        Op::VirtCreate { spec } => {
            let disk_path = virt::create_vm(&spec).await?;
            Ok(Event::Value { value: json!({ "diskPath": disk_path }) })
        }
        Op::VirtAction { name, action } => {
            virt::vm_action(&name, &action).await?;
            Ok(Event::Ok)
        }
        Op::SysextToggle { name, enable } => {
            virt::toggle_sysext(&name, enable).await?;
            Ok(Event::Ok)
        }
        Op::Terminal { .. } => Err(CoreError::bad("terminal sessions need a dedicated connection")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoUsers;
    impl SystemView for NoUsers {
        fn uid_of(&self, _: &str) -> Option<u32> {
            None
        }
    }

    async fn one(op: Op) -> Event {
        let ctx = Arc::new(Context { share_root: std::env::temp_dir(), state_dir: std::env::temp_dir(), system: Box::new(NoUsers) });
        let (tx, mut rx) = mpsc::channel(16);
        execute(op, ctx, tx).await;
        let mut last = None;
        while let Some(ev) = rx.recv().await {
            last = Some(ev);
        }
        last.unwrap()
    }

    #[tokio::test]
    async fn policy_is_enforced_before_running() {
        let ev = one(Op::Run { program: "sh".into(), args: vec!["-c".into(), "id".into()], stdin: None, timeout_secs: 5 }).await;
        assert!(matches!(ev, Event::Error { error } if error.kind == crate::ErrorKind::Forbidden));
        let ev = one(Op::Stream { program: "apt-get".into(), args: vec!["install".into(), "x".into()] }).await;
        assert!(matches!(ev, Event::Error { error } if error.kind == crate::ErrorKind::Forbidden));
    }

    #[tokio::test]
    async fn ping_answers() {
        assert!(matches!(one(Op::Ping).await, Event::Value { .. }));
    }
}
