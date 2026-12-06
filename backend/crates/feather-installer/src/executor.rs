//! 16-stage Feather OS installation executor.
//!
//! Design invariants:
//! - Every progress percentage and byte counter comes from real I/O (never simulated timers).
//! - Target disk serial, size, and mount state are revalidated immediately before partitioning.
//! - State is persisted to `<state_dir>/install-state.json` so closing/reloading the browser
//!   or reconnecting from another device resumes watching the live install.
//! - Recovery keys are kept in memory only and cleared after the user confirms saving them.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use argon2::{
    Argon2,
    password_hash::{PasswordHasher, SaltString},
};
use feather_core::{CoreError, exec, networkd, power};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncWriteExt},
    sync::broadcast,
};

use crate::{disks::revalidate_target_disk, plan::InstallPlan};

pub const STAGE_DEFS: [(&str, &str); 16] = [
    ("verify_image", "Verify installer image signature"),
    ("export_settings", "Export current Feather settings"),
    ("partition_disk", "Create partitions on target disk"),
    ("setup_encryption", "Set up disk encryption and enrol TPM"),
    ("format_state", "Format boot and state partitions"),
    ("write_slot_a", "Write system image to slot A"),
    ("verify_slot_a", "Verify slot A checksum"),
    ("write_recovery", "Write recovery image"),
    ("install_bootloader", "Install bootloader and boot entries"),
    ("enroll_mok", "Enrol Secure Boot key for ZFS"),
    ("write_network_host", "Write network, power and host settings"),
    ("create_admin", "Create administrator account"),
    ("enable_modules", "Enable features and modules"),
    ("record_storage", "Record data storage configuration"),
    ("restore_settings", "Restore exported settings"),
    ("final_checks", "Final checks and save install report"),
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StageState {
    Pending,
    Running,
    Done,
    Skipped,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StageStatus {
    pub index: usize,
    pub id: String,
    pub label: String,
    pub state: StageState,
    pub elapsed_secs: Option<u64>,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ByteProgress {
    pub bytes_written: u64,
    pub bytes_total: u64,
    pub bytes_per_sec: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallLogEntry {
    pub ts: String,
    pub level: String, // "info" | "ok" | "warn" | "error"
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallResultInfo {
    pub hostname: String,
    pub local_url: String,
    pub ip_url: Option<String>,
    pub cert_fingerprint_sha256: String,
    pub has_recovery_key: bool,
    pub recovery_key_confirmed: bool,
    pub mok_password: Option<String>,
    pub report_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallSnapshot {
    /// "idle" | "running" | "succeeded" | "failed" | "cancelled"
    pub status: String,
    pub current_stage: usize,
    pub overall_percent: u8,
    pub stages: Vec<StageStatus>,
    pub bytes: Option<ByteProgress>,
    pub logs: Vec<InstallLogEntry>,
    pub error: Option<String>,
    pub result: Option<InstallResultInfo>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InstallEvent {
    Snapshot { snapshot: Box<InstallSnapshot> },
    Log { entry: InstallLogEntry },
    Done { status: String, error: Option<String> },
}

pub struct InstallRunner {
    image_dir: PathBuf,
    state_dir: PathBuf,
    snapshot: Mutex<InstallSnapshot>,
    /// Held in RAM only until user reveals/saves and confirms; never written to logs or install-state.json.
    recovery_key: Mutex<Option<String>>,
    cancel_flag: AtomicBool,
    tx: broadcast::Sender<InstallEvent>,
}

impl InstallRunner {
    pub fn new(image_dir: PathBuf, state_dir: PathBuf) -> Arc<Self> {
        let (tx, _) = broadcast::channel(256);
        let initial = load_persisted_state(&state_dir).unwrap_or_else(default_snapshot);
        Arc::new(Self {
            image_dir,
            state_dir,
            snapshot: Mutex::new(initial),
            recovery_key: Mutex::new(None),
            cancel_flag: AtomicBool::new(false),
            tx,
        })
    }

    pub fn snapshot(&self) -> InstallSnapshot {
        self.snapshot.lock().unwrap().clone()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<InstallEvent> {
        self.tx.subscribe()
    }

    pub fn cancel(&self) {
        self.cancel_flag.store(true, Ordering::SeqCst);
    }

    pub fn recovery_key(&self) -> Option<String> {
        self.recovery_key.lock().unwrap().clone()
    }

    pub fn confirm_recovery_key(&self) {
        *self.recovery_key.lock().unwrap() = None;
        let mut snap = self.snapshot.lock().unwrap();
        if let Some(res) = snap.result.as_mut() {
            res.recovery_key_confirmed = true;
            res.has_recovery_key = false;
        }
        persist_state(&self.state_dir, &snap);
    }

    /// Start the 16-stage installation in a background Tokio task.
    pub fn start(self: &Arc<Self>, plan: InstallPlan, confirm_last4: &str) -> Result<(), CoreError> {
        let validation = plan.validate();
        if !validation.valid {
            return Err(CoreError::bad(validation.errors.join(" ")));
        }
        if !confirm_last4.trim().eq_ignore_ascii_case(&validation.serial_last4) {
            return Err(CoreError::bad(format!(
                "confirmation mismatch: type the last 4 characters of the disk serial (`{}`)",
                validation.serial_last4
            )));
        }

        {
            let mut snap = self.snapshot.lock().unwrap();
            if snap.status == "running" {
                return Err(CoreError::conflict("an installation is already in progress"));
            }
            *snap = default_snapshot();
            snap.status = "running".into();
            if let Some(stage3) = snap.stages.get_mut(2) {
                stage3.label = format!("Create partitions on {}", plan.system_disk.serial);
            }
            persist_state(&self.state_dir, &snap);
        }

        self.cancel_flag.store(false, Ordering::SeqCst);
        let runner = Arc::clone(self);
        tokio::spawn(async move {
            runner.run_all(plan).await;
        });
        Ok(())
    }

    fn log(&self, level: &str, text: impl Into<String>) {
        let entry = InstallLogEntry {
            ts: timestamp_hms(),
            level: level.into(),
            text: text.into(),
        };
        {
            let mut snap = self.snapshot.lock().unwrap();
            snap.logs.push(entry.clone());
            if snap.logs.len() > 2000 {
                snap.logs.remove(0);
            }
        }
        let _ = self.tx.send(InstallEvent::Log { entry });
    }

    fn emit_snapshot(&self) {
        let snap = {
            let s = self.snapshot.lock().unwrap();
            persist_state(&self.state_dir, &s);
            s.clone()
        };
        let _ = self.tx.send(InstallEvent::Snapshot { snapshot: Box::new(snap) });
    }

    fn set_stage(&self, idx: usize, state: StageState, elapsed: Option<u64>, detail: Option<String>) {
        {
            let mut snap = self.snapshot.lock().unwrap();
            snap.current_stage = idx;
            if let Some(st) = snap.stages.get_mut(idx) {
                st.state = state;
                if elapsed.is_some() {
                    st.elapsed_secs = elapsed;
                }
                st.detail = detail;
            }
            let completed = snap
                .stages
                .iter()
                .filter(|s| matches!(s.state, StageState::Done | StageState::Skipped))
                .count();
            snap.overall_percent = ((completed * 100) / snap.stages.len().max(1)) as u8;
        }
        self.emit_snapshot();
    }

    fn set_bytes(&self, written: u64, total: u64, bps: u64) {
        {
            let mut snap = self.snapshot.lock().unwrap();
            snap.bytes = Some(ByteProgress {
                bytes_written: written,
                bytes_total: total,
                bytes_per_sec: bps,
            });
            if total > 0 {
                let stage_frac = (written as f64 / total as f64).clamp(0.0, 1.0);
                let completed = snap
                    .stages
                    .iter()
                    .filter(|s| matches!(s.state, StageState::Done | StageState::Skipped))
                    .count() as f64;
                let total_stages = snap.stages.len().max(1) as f64;
                snap.overall_percent = (((completed + stage_frac) / total_stages) * 100.0).min(99.0) as u8;
            }
        }
        self.emit_snapshot();
    }

    fn check_cancelled(&self) -> Result<(), CoreError> {
        if self.cancel_flag.load(Ordering::SeqCst) {
            Err(CoreError::conflict("installation cancelled by user"))
        } else {
            Ok(())
        }
    }

    async fn run_all(self: Arc<Self>, plan: InstallPlan) {
        let res = self.execute_stages(&plan).await;
        match res {
            Ok(result_info) => {
                {
                    let mut snap = self.snapshot.lock().unwrap();
                    snap.status = "succeeded".into();
                    snap.overall_percent = 100;
                    snap.bytes = None;
                    snap.result = Some(result_info);
                }
                self.emit_snapshot();
                let _ = self.tx.send(InstallEvent::Done {
                    status: "succeeded".into(),
                    error: None,
                });
            }
            Err(err) => {
                let cancelled = self.cancel_flag.load(Ordering::SeqCst);
                let status = if cancelled { "cancelled" } else { "failed" };
                self.log("error", &err.message);
                {
                    let mut snap = self.snapshot.lock().unwrap();
                    let cur = snap.current_stage;
                    if let Some(st) = snap.stages.get_mut(cur)
                        && st.state == StageState::Running
                    {
                        st.state = StageState::Failed;
                        st.detail = Some(err.message.clone());
                    }
                    snap.status = status.into();
                    snap.error = Some(err.message.clone());
                    snap.bytes = None;
                }
                self.emit_snapshot();
                let _ = self.tx.send(InstallEvent::Done {
                    status: status.into(),
                    error: Some(err.message),
                });
            }
        }
    }

    async fn execute_stages(&self, plan: &InstallPlan) -> Result<InstallResultInfo, CoreError> {
        // Stage 1: Verify installer image & environment
        let t = Instant::now();
        self.set_stage(0, StageState::Running, None, None);
        self.check_cancelled()?;

        if cfg!(not(target_os = "linux")) {
            return Err(CoreError::unavailable(format!(
                "Feather OS installation writes Linux GPT partitions and EROFS images and requires booting the Linux installer ISO (current host: {}).",
                std::env::consts::OS
            )));
        }

        let sys_img = self.image_dir.join("feather-system.erofs");
        let rec_img = self.image_dir.join("feather-recovery.erofs");
        let hashes = verify_media(&self.image_dir).await?;
        let actual_sys_hash = &hashes[0];
        self.log("ok", "release signature and all boot payload digests verified");
        self.set_stage(0, StageState::Done, Some(t.elapsed().as_secs()), None);

        // Stage 2: Export existing Feather settings if present
        let t = Instant::now();
        self.set_stage(1, StageState::Running, None, None);
        self.check_cancelled()?;
        let exported_tar = self.state_dir.join("exported-settings.tar");
        let mut had_export = false;
        if matches!(plan.install_type, crate::plan::InstallType::ReinstallKeepData | crate::plan::InstallType::Repair) {
            self.log("info", "checking for existing feather-state partition to export settings");
            let disk = revalidate_target_disk(&plan.system_disk.by_id,&plan.system_disk.serial,plan.system_disk.expected_size_bytes).await?;
            let old_partition = part_path(&disk.path,5);
            let mnt = self.state_dir.join("old-state");
            let _ = tokio::fs::create_dir_all(&mnt).await;
            if let Ok(out) = exec::run(
                "mount",
                &["-o".into(), "ro".into(), old_partition, mnt.display().to_string()],
                None,
                Duration::from_secs(15),
            )
            .await
                && out.code == 0
            {
                let tar_out = exec::run(
                    "tar",
                    &["-cf".into(), exported_tar.display().to_string(), "-C".into(), mnt.display().to_string(), ".".into()],
                    None,
                    Duration::from_secs(120),
                )
                .await;
                let _ = exec::run("umount", &[mnt.display().to_string()], None, Duration::from_secs(15)).await;
                if tar_out.is_ok_and(|o| o.code == 0) {
                    had_export = true;
                    self.log("ok", format!("exported previous settings → {}", exported_tar.display()));
                }
            }
            if !had_export { return Err(CoreError::bad("Could not preserve the selected disk state; installation stopped before partitioning")); }
            self.set_stage(1, StageState::Done, Some(t.elapsed().as_secs()), None);
        } else {
            self.log("info", "fresh install — no previous settings to export");
            self.set_stage(1, StageState::Skipped, Some(0), None);
        }

        // Stage 3: Revalidate target disk & partition with sgdisk
        let t = Instant::now();
        self.set_stage(2, StageState::Running, None, None);
        self.check_cancelled()?;
        let verified_disk = revalidate_target_disk(
            &plan.system_disk.by_id,
            &plan.system_disk.serial,
            plan.system_disk.expected_size_bytes,
        )
        .await?;
        let target_dev = verified_disk.by_id.as_deref().unwrap_or(&verified_disk.path).to_owned();
        self.log("ok", format!("revalidated {} (serial {})", target_dev, plan.system_disk.serial));

        run_checked(
            "sgdisk",
            &[
                "--zap-all",
                "-n", "6:0:+1M", "-t", "6:ef02",
                "-n", "1:0:+512M", "-t", "1:ef00", "-c", "1:FEATHER-ESP",
                "-n", "2:0:+4G", "-t", "2:8300", "-c", "2:feather-a",
                "-n", "3:0:+4G", "-t", "3:8300", "-c", "3:feather-b",
                "-n", "4:0:+1536M", "-t", "4:8300", "-c", "4:feather-recovery",
                "-n", "5:0:0", "-t", "5:8300", "-c", "5:feather-state",
                &target_dev,
            ],
            Duration::from_secs(60),
        )
        .await?;
        let _ = exec::run("udevadm", &["settle".into()], None, Duration::from_secs(15)).await;
        self.log("ok", format!("sgdisk: wrote boot and state partitions to {target_dev}"));
        self.set_stage(2, StageState::Done, Some(t.elapsed().as_secs()), None);

        let p1 = part_path(&target_dev, 1);
        let p2 = part_path(&target_dev, 2);
        let p4 = part_path(&target_dev, 4);
        let p5 = part_path(&target_dev, 5);

        // Stage 4: Disk encryption (LUKS2 + TPM2)
        let t = Instant::now();
        self.set_stage(3, StageState::Running, None, None);
        self.check_cancelled()?;
        let state_block = if plan.system_disk.encrypt_luks2 {
            let rec_key = generate_recovery_key();
            let key_stdin = rec_key.clone();
            run_checked_stdin(
                "cryptsetup",
                &["luksFormat", "--type", "luks2", "--batch-mode", "--label", "feather-state-luks", &p5, "-"],
                &key_stdin,
                Duration::from_secs(60),
            )
            .await?;
            run_checked_stdin("cryptsetup", &["open", "--key-file", "-", &p5, "feather-state"], &key_stdin, Duration::from_secs(30)).await?;
            if plan.system_disk.enroll_tpm2 {
                let enroll = exec::run(
                    "systemd-cryptenroll",
                    &["--tpm2-device=auto".into(), "--tpm2-pcrs=7".into(), p5.clone()],
                    Some(&key_stdin),
                    Duration::from_secs(30),
                )
                .await;
                if enroll.is_ok_and(|o| o.code == 0) {
                    self.log("ok", "enrolled TPM 2.0 (PCR 7) for automatic unlock");
                } else {
                    self.log("warn", "TPM 2.0 enrollment unavailable; unlock will use the recovery key");
                }
            }
            *self.recovery_key.lock().unwrap() = Some(rec_key);
            self.log("ok", "LUKS2 initialized · recovery key held in memory until saved");
            self.set_stage(3, StageState::Done, Some(t.elapsed().as_secs()), None);
            "/dev/mapper/feather-state".to_owned()
        } else {
            self.log("info", "system disk encryption not selected");
            self.set_stage(3, StageState::Skipped, Some(0), None);
            p5.clone()
        };

        // Stage 5: Format ESP and state partitions
        let t = Instant::now();
        self.set_stage(4, StageState::Running, None, None);
        self.check_cancelled()?;
        run_checked("mkfs.vfat", &["-F", "32", "-n", "FEATHER-ESP", &p1], Duration::from_secs(30)).await?;
        run_checked("mkfs.ext4", &["-F", "-L", "feather-state", &state_block], Duration::from_secs(90)).await?;
        self.log("ok", "formatted EFI system partition and feather-state (ext4)");
        self.set_stage(4, StageState::Done, Some(t.elapsed().as_secs()), None);

        // Stage 6: Write system image to slot A with real byte progress
        let t = Instant::now();
        self.set_stage(5, StageState::Running, None, None);
        self.check_cancelled()?;
        self.log("info", format!("writing {} → slot A ({p2})", sys_img.display()));
        let written = copy_with_progress(&sys_img, Path::new(&p2), &self.cancel_flag, |w, tot, bps| {
            self.set_bytes(w, tot, bps);
        })
        .await?;
        self.log("ok", format!("wrote {written} bytes to slot A"));
        self.set_stage(5, StageState::Done, Some(t.elapsed().as_secs()), None);

        // Stage 7: Verify slot A checksum
        let t = Instant::now();
        self.set_stage(6, StageState::Running, None, None);
        self.check_cancelled()?;
        let slot_hash = verify_sha256_prefix(Path::new(&p2), written).await?;
        if !slot_hash.eq_ignore_ascii_case(actual_sys_hash) {
            return Err(CoreError::internal("slot A verification failed: written bytes do not match source image checksum"));
        }
        self.log("ok", format!("slot A checksum verified ({}…)", &slot_hash[..16]));
        self.set_stage(6, StageState::Done, Some(t.elapsed().as_secs()), None);

        // Stage 8: Write recovery image
        let t = Instant::now();
        self.set_stage(7, StageState::Running, None, None);
        self.check_cancelled()?;
        let rec_written = copy_with_progress(&rec_img, Path::new(&p4), &self.cancel_flag, |w, tot, bps| {
            self.set_bytes(w, tot, bps);
        }).await?;
        if verify_sha256_prefix(Path::new(&p4), rec_written).await? != hashes[1] {
            return Err(CoreError::internal("recovery image read-back failed"));
        }
        self.set_stage(7, StageState::Done, Some(t.elapsed().as_secs()), None);

        // Mount state & ESP to configure target system
        let target_mnt = self.state_dir.join("target-state");
        let esp_mnt = self.state_dir.join("target-esp");
        tokio::fs::create_dir_all(&target_mnt).await.map_err(|e| CoreError::internal(e.to_string()))?;
        tokio::fs::create_dir_all(&esp_mnt).await.map_err(|e| CoreError::internal(e.to_string()))?;
        run_checked("mount", &[&state_block, &target_mnt.display().to_string()], Duration::from_secs(15)).await?;
        run_checked("mount", &[&p1, &esp_mnt.display().to_string()], Duration::from_secs(15)).await?;

        // Stage 9: Install bootloader & A/B boot counting
        let t = Instant::now();
        self.set_stage(8, StageState::Running, None, None);
        self.check_cancelled()?;
        let grub_dir = esp_mnt.join("EFI/feather");
        tokio::fs::create_dir_all(&grub_dir).await.map_err(|e| CoreError::internal(e.to_string()))?;
        let grub_cfg = render_grub_ab_cfg(&plan.network.hostname, plan.power.screen_blank_secs);
        tokio::fs::write(grub_dir.join("grub.cfg"), grub_cfg)
            .await
            .map_err(|e| CoreError::internal(e.to_string()))?;
        let boot = esp_mnt.join("boot");
        for (src,dst) in [("vmlinuz","A/vmlinuz"),("initrd.img","A/initrd.img"),
                           ("vmlinuz-recovery","recovery/vmlinuz"),("initrd-recovery.img","recovery/initrd.img")] {
            let dest = boot.join(dst);
            tokio::fs::create_dir_all(dest.parent().unwrap()).await.map_err(|e| CoreError::internal(e.to_string()))?;
            tokio::fs::copy(self.image_dir.join(src), dest).await.map_err(|e| CoreError::internal(e.to_string()))?;
        }
        let boot_arg = format!("--boot-directory={}",boot.display());
        if Path::new("/sys/firmware/efi").exists() {
            let esp_arg = format!("--efi-directory={}",esp_mnt.display());
            run_checked("grub-install", &["--target=x86_64-efi", &esp_arg, &boot_arg,
                "--bootloader-id=feather","--removable","--no-nvram"], Duration::from_secs(60)).await?;
        } else {
            run_checked("grub-install", &["--target=i386-pc",&boot_arg,&target_dev], Duration::from_secs(60)).await?;
        }
        tokio::fs::copy(grub_dir.join("grub.cfg"),boot.join("grub/grub.cfg")).await.map_err(|e| CoreError::internal(e.to_string()))?;
        let env_file = grub_dir.join("grubenv");
        let env_file = env_file.to_string_lossy();
        run_checked("grub-editenv", &[&env_file,"create"],Duration::from_secs(10)).await?;
        run_checked("grub-editenv", &[&env_file,"set","ORDER=A B","A_OK=1","A_TRY=0","B_OK=0","B_TRY=0"],Duration::from_secs(10)).await?;
        self.log("ok", "installed bootloader with A/B boot-counting entries and Feather Recovery");
        self.set_stage(8, StageState::Done, Some(t.elapsed().as_secs()), None);

        // Stage 10: MOK enrollment for Secure Boot + ZFS
        let t = Instant::now();
        self.set_stage(9, StageState::Running, None, None);
        self.check_cancelled()?;
        let mok_cert = self.image_dir.join("feather-mok.der");
        let mok_password = if mok_cert.exists() && plan.modules.iter().any(|m| m == "zfs") {
            let pw = format!("{:08}", random_u32() % 100_000_000);
            let stdin_pw = format!("{pw}\n{pw}\n");
            let res = exec::run(
                "mokutil",
                &["--import".into(), mok_cert.display().to_string()],
                Some(&stdin_pw),
                Duration::from_secs(20),
            )
            .await;
            if res.is_ok_and(|o| o.code == 0) {
                self.log("ok", "staged Feather MOK for Secure Boot enrollment at next reboot");
                self.set_stage(9, StageState::Done, Some(t.elapsed().as_secs()), None);
                Some(pw)
            } else {
                self.log("warn", "mokutil unavailable or Secure Boot off — skipped MOK staging");
                self.set_stage(9, StageState::Skipped, Some(0), None);
                None
            }
        } else {
            self.set_stage(9, StageState::Skipped, Some(0), None);
            None
        };

        // Stage 11: Write network, hostname, locale, and power profile
        let t = Instant::now();
        self.set_stage(10, StageState::Running, None, None);
        self.check_cancelled()?;
        let etc_overlay = target_mnt.join("etc");
        tokio::fs::create_dir_all(&etc_overlay).await.map_err(|e| CoreError::internal(e.to_string()))?;
        tokio::fs::write(etc_overlay.join("hostname"), format!("{}\n", plan.network.hostname))
            .await
            .map_err(|e| CoreError::internal(e.to_string()))?;
        if let Some(ref iface) = plan.network.interface
            && !iface.is_empty()
        {
            let net_cfg = networkd::InterfaceConfig {
                mode: plan.network.mode.clone(),
                address: plan.network.address_cidr.clone(),
                gateway: plan.network.gateway.clone(),
                dns: plan.network.dns.clone(),
            };
            networkd::validate_config(&net_cfg).map_err(CoreError::bad)?;
            let rendered = networkd::render(iface, &net_cfg);
            let net_dir = etc_overlay.join("systemd/network");
            tokio::fs::create_dir_all(&net_dir).await.map_err(|e| CoreError::internal(e.to_string()))?;
            tokio::fs::write(net_dir.join(format!("10-feather-{iface}.network")), rendered)
                .await
                .map_err(|e| CoreError::internal(e.to_string()))?;
        }
        power::apply_to_root(&target_mnt, &plan.power, false).await?;
        self.log("ok", format!("wrote hostname `{}` and Power & device profile", plan.network.hostname));
        self.set_stage(10, StageState::Done, Some(t.elapsed().as_secs()), None);

        // Stage 12: Create administrator account in target SQLite database
        let t = Instant::now();
        self.set_stage(11, StageState::Running, None, None);
        self.check_cancelled()?;
        let db_dir = target_mnt.join("var/lib/featheros");
        tokio::fs::create_dir_all(&db_dir).await.map_err(|e| CoreError::internal(e.to_string()))?;
        seed_admin_database(&db_dir.join("feather.db"), plan).await?;
        self.log("ok", format!("created administrator `{}` with Argon2id hash", plan.account.username));
        self.set_stage(11, StageState::Done, Some(t.elapsed().as_secs()), None);

        // Stage 13: Enable features & modules
        let t = Instant::now();
        self.set_stage(12, StageState::Running, None, None);
        self.check_cancelled()?;
        let modules_toml = toml::to_string_pretty(&serde_json::json!({
            "profiles": plan.profiles,
            "modules": plan.modules,
            "auto_security_updates": plan.account.auto_security_updates,
            "telemetry_opt_in": plan.account.telemetry_opt_in,
        }))
        .map_err(|e| CoreError::internal(e.to_string()))?;
        tokio::fs::write(db_dir.join("modules.toml"), modules_toml)
            .await
            .map_err(|e| CoreError::internal(e.to_string()))?;
        self.log("ok", format!("configured {} module(s)", plan.modules.len()));
        self.set_stage(12, StageState::Done, Some(t.elapsed().as_secs()), None);

        // Stage 14: Record data storage configuration
        let t = Instant::now();
        self.set_stage(13, StageState::Running, None, None);
        self.check_cancelled()?;
        let storage_json = serde_json::to_string_pretty(&plan.data_storage)
            .map_err(|e| CoreError::internal(e.to_string()))?;
        tokio::fs::write(db_dir.join("initial-storage.json"), storage_json)
            .await
            .map_err(|e| CoreError::internal(e.to_string()))?;
        self.log("ok", "saved data storage plan (existing pools stay read-only until confirmed)");
        self.set_stage(13, StageState::Done, Some(t.elapsed().as_secs()), None);

        // Stage 15: Restore exported settings if applicable
        let t = Instant::now();
        self.set_stage(14, StageState::Running, None, None);
        self.check_cancelled()?;
        if had_export && exported_tar.exists() {
            run_checked(
                "tar",
                &["-xf", &exported_tar.display().to_string(), "-C", &target_mnt.display().to_string()],
                Duration::from_secs(120),
            )
            .await?;
            self.log("ok", "restored previous Feather settings");
            self.set_stage(14, StageState::Done, Some(t.elapsed().as_secs()), None);
        } else {
            self.set_stage(14, StageState::Skipped, Some(0), None);
        }

        // Stage 16: Final checks, TLS cert fingerprint, install report, clean unmount
        let t = Instant::now();
        self.set_stage(15, StageState::Running, None, None);
        let tls_dir = db_dir.join("tls");
        std::fs::create_dir_all(&tls_dir).map_err(|e| CoreError::internal(e.to_string()))?;
        let cert_fp = generate_initial_tls_cert(&tls_dir, &plan.network.hostname)?;
        let report_path = db_dir.join("install-report.json");
        let report = serde_json::json!({
            "installed_at": timestamp_hms(),
            "hostname": plan.network.hostname,
            "target_disk": plan.system_disk.by_id,
            "target_serial": plan.system_disk.serial,
            "encrypted": plan.system_disk.encrypt_luks2,
            "profiles": plan.profiles,
            "modules": plan.modules,
            "cert_fingerprint_sha256": cert_fp,
        });
        tokio::fs::write(&report_path, serde_json::to_string_pretty(&report).unwrap_or_default())
            .await
            .map_err(|e| CoreError::internal(e.to_string()))?;

        run_checked("sync",&[],Duration::from_secs(30)).await?;
        run_checked("umount",&[&esp_mnt.to_string_lossy()],Duration::from_secs(15)).await?;
        run_checked("umount",&[&target_mnt.to_string_lossy()],Duration::from_secs(15)).await?;
        if plan.system_disk.encrypt_luks2 {
            let _ = exec::run("cryptsetup", &["close".into(), "feather-state".into()], None, Duration::from_secs(15)).await;
        }
        self.log("ok", "all filesystems synced and unmounted cleanly");
        self.set_stage(15, StageState::Done, Some(t.elapsed().as_secs()), None);

        Ok(InstallResultInfo {
            hostname: plan.network.hostname.clone(),
            local_url: format!("https://{}.local:8443", plan.network.hostname),
            ip_url: plan
                .network
                .address_cidr
                .as_deref()
                .and_then(|c| c.split('/').next())
                .map(|ip| format!("https://{ip}:8443")),
            cert_fingerprint_sha256: cert_fp,
            has_recovery_key: plan.system_disk.encrypt_luks2,
            recovery_key_confirmed: !plan.system_disk.encrypt_luks2,
            mok_password,
            report_path: report_path.display().to_string(),
        })
    }
}

pub fn default_snapshot() -> InstallSnapshot {
    InstallSnapshot {
        status: "idle".into(),
        current_stage: 0,
        overall_percent: 0,
        stages: STAGE_DEFS
            .iter()
            .enumerate()
            .map(|(index, (id, label))| StageStatus {
                index,
                id: (*id).into(),
                label: (*label).into(),
                state: StageState::Pending,
                elapsed_secs: None,
                detail: None,
            })
            .collect(),
        bytes: None,
        logs: Vec::new(),
        error: None,
        result: None,
    }
}

fn persist_state(state_dir: &Path, snap: &InstallSnapshot) {
    let _ = std::fs::create_dir_all(state_dir);
    if let Ok(json) = serde_json::to_string_pretty(snap) {
        let tmp = state_dir.join("install-state.json.tmp");
        let dst = state_dir.join("install-state.json");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(tmp, dst);
        }
    }
}

fn load_persisted_state(state_dir: &Path) -> Option<InstallSnapshot> {
    let text = std::fs::read_to_string(state_dir.join("install-state.json")).ok()?;
    let mut snap: InstallSnapshot = serde_json::from_str(&text).ok()?;
    if snap.status == "running" {
        snap.status = "failed".into();
        snap.error = Some("Installer restarted while installation was in progress.".into());
    }
    Some(snap)
}

fn part_path(disk: &str, num: u8) -> String {
    if disk.contains("/by-id/") {
        format!("{disk}-part{num}")
    } else if disk.chars().last().is_some_and(|c| c.is_ascii_digit()) {
        format!("{disk}p{num}")
    } else {
        format!("{disk}{num}")
    }
}

/// Generate an 8-group × 6-digit LUKS2 recovery key (e.g. `482910-192034-...`).
pub fn generate_recovery_key() -> String {
    let mut groups = Vec::with_capacity(8);
    for _ in 0..8 {
        groups.push(format!("{:06}", random_u32() % 1_000_000));
    }
    groups.join("-")
}

fn random_u32() -> u32 {
    let mut b = [0u8; 4];
    OsRng.fill_bytes(&mut b);
    u32::from_be_bytes(b)
}

/// Stream-copy `src` to `dst`, invoking `on_progress(written, total, bytes_per_sec)` with real I/O measurements.
pub async fn copy_with_progress<F>(
    src: &Path,
    dst: &Path,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<u64, CoreError>
where
    F: FnMut(u64, u64, u64),
{
    let total = tokio::fs::metadata(src)
        .await
        .map_err(|e| CoreError::internal(format!("stat {}: {e}", src.display())))?
        .len();
    let mut reader = File::open(src)
        .await
        .map_err(|e| CoreError::internal(format!("open {}: {e}", src.display())))?;
    let mut writer = tokio::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dst)
        .await
        .map_err(|e| CoreError::internal(format!("open {}: {e}", dst.display())))?;

    let mut buf = vec![0u8; 4 * 1024 * 1024];
    let mut written: u64 = 0;
    let started = Instant::now();
    let mut last_emit = Instant::now();

    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(CoreError::conflict("installation cancelled by user"));
        }
        let n = reader
            .read(&mut buf)
            .await
            .map_err(|e| CoreError::internal(format!("read error: {e}")))?;
        if n == 0 {
            break;
        }
        writer
            .write_all(&buf[..n])
            .await
            .map_err(|e| CoreError::internal(format!("write error: {e}")))?;
        written += n as u64;

        if last_emit.elapsed() >= Duration::from_millis(250) || written == total {
            let secs = started.elapsed().as_secs_f64().max(0.001);
            let bps = (written as f64 / secs) as u64;
            on_progress(written, total, bps);
            last_emit = Instant::now();
        }
    }
    writer.flush().await.map_err(|e| CoreError::internal(format!("flush error: {e}")))?;
    Ok(written)
}

pub async fn verify_sha256_file(path: &Path) -> Result<String, CoreError> {
    let total = tokio::fs::metadata(path)
        .await
        .map_err(|e| CoreError::internal(format!("stat {}: {e}", path.display())))?
        .len();
    verify_sha256_prefix(path, total).await
}

pub async fn verify_sha256_prefix(path: &Path, byte_len: u64) -> Result<String, CoreError> {
    let mut f = File::open(path)
        .await
        .map_err(|e| CoreError::internal(format!("open {}: {e}", path.display())))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    let mut remaining = byte_len;
    while remaining > 0 {
        let want = (remaining as usize).min(buf.len());
        let n = f
            .read(&mut buf[..want])
            .await
            .map_err(|e| CoreError::internal(format!("read {}: {e}", path.display())))?;
        if n == 0 {
            return Err(CoreError::internal("unexpected end of image during verification"));
        }
        hasher.update(&buf[..n]);
        remaining -= n as u64;
    }
    Ok(hex::encode(hasher.finalize()))
}

const PAYLOADS: [&str; 6] = ["feather-system.erofs","feather-recovery.erofs","vmlinuz","initrd.img","vmlinuz-recovery","initrd-recovery.img"];

pub async fn verify_media(dir: &Path) -> Result<Vec<String>,CoreError> {
    let manifest = dir.join("SHA256SUMS");
    let signature = dir.join("SHA256SUMS.sig");
    run_checked("openssl", &["dgst","-sha256","-verify","/etc/feather-installer/release.pub",
        "-signature",&signature.to_string_lossy(),&manifest.to_string_lossy()],Duration::from_secs(20)).await?;
    let text = tokio::fs::read_to_string(manifest).await.map_err(|e| CoreError::internal(e.to_string()))?;
    let mut hashes = Vec::new();
    for name in PAYLOADS {
        let mut matches = text.lines().filter_map(|line| line.split_once("  ")).filter(|(_,file)| *file==name);
        let (hash,_) = matches.next().ok_or_else(|| CoreError::bad(format!("missing manifest entry for {name}")))?;
        let file = dir.join(name);
        let limit = match name { "feather-system.erofs" => crate::plan::SLOT_BYTES,
            "feather-recovery.erofs" => crate::plan::RECOVERY_BYTES, _ => 100 * 1024 * 1024 };
        let size = tokio::fs::metadata(&file).await.map_err(|e| CoreError::bad(format!("missing {name}: {e}")))?.len();
        if size == 0 || size > limit { return Err(CoreError::bad(format!("invalid payload size for {name}"))); }
        let digest = verify_sha256_file(&file).await?;
        if matches.next().is_some() || !hash.eq_ignore_ascii_case(&digest) { return Err(CoreError::bad(format!("invalid manifest digest for {name}"))); }
        hashes.push(digest);
    }
    Ok(hashes)
}

pub fn render_grub_ab_cfg(hostname: &str, consoleblank_secs: u32) -> String {
    include_str!("../grub.cfg").replace("@HOST@",hostname).replace("@BLANK@",&consoleblank_secs.to_string())
}

async fn seed_admin_database(db_path: &Path, plan: &InstallPlan) -> Result<(), CoreError> {
    let pw = plan
        .account
        .password
        .as_deref()
        .ok_or_else(|| CoreError::bad("missing administrator password"))?;
    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default()
        .hash_password(pw.as_bytes(), &salt)
        .map_err(|e| CoreError::internal(format!("hash password: {e}")))?
        .to_string();

    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(db_path).create_if_missing(true).foreign_keys(true);
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .map_err(|e| CoreError::internal(format!("open target DB: {e}")))?;

    sqlx::migrate!("../../migrations")
        .run(&pool)
        .await
        .map_err(|e| CoreError::internal(format!("migrate installer database: {e}")))?;

    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    sqlx::query(
        "INSERT INTO users (username, display_name, password_hash, role, session_version, created_at) VALUES (?, ?, ?, 'admin', 1, ?)",
    )
    .bind(&plan.account.username)
    .bind(&plan.account.display_name)
    .bind(&hash)
    .bind(now)
    .execute(&pool)
    .await
    .map_err(|e| CoreError::internal(e.to_string()))?;

    sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES ('oobe_pending', 'true')")
        .execute(&pool)
        .await
        .map_err(|e| CoreError::internal(e.to_string()))?;

    pool.close().await;
    Ok(())
}

fn generate_initial_tls_cert(dir: &Path, hostname: &str) -> Result<String, CoreError> {
    let names = vec![format!("{hostname}.local"), hostname.to_owned(), "localhost".into()];
    let cert = rcgen::generate_simple_self_signed(names)
        .map_err(|e| CoreError::internal(format!("generate TLS cert: {e}")))?;
    let der = cert.cert.der();
    let digest = Sha256::digest(der);
    let fp = digest
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":");
    std::fs::write(dir.join("cert.pem"), cert.cert.pem()).map_err(|e| CoreError::internal(e.to_string()))?;
    let key = dir.join("key.pem");
    std::fs::write(&key, cert.key_pair.serialize_pem()).map_err(|e| CoreError::internal(e.to_string()))?;
    #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; std::fs::set_permissions(key,std::fs::Permissions::from_mode(0o600)).map_err(|e| CoreError::internal(e.to_string()))?; }
    Ok(fp)
}

async fn run_checked(program: &str, args: &[&str], timeout: Duration) -> Result<(), CoreError> {
    let owned: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
    let out = exec::run(program, &owned, None, timeout).await?;
    if out.code == 0 {
        Ok(())
    } else {
        Err(CoreError::internal(format!(
            "{program} exited with {}: {}",
            out.code,
            out.stderr.trim()
        )))
    }
}

async fn run_checked_stdin(program: &str, args: &[&str], stdin: &str, timeout: Duration) -> Result<(), CoreError> {
    let owned: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
    let out = exec::run(program, &owned, Some(stdin), timeout).await?;
    if out.code == 0 {
        Ok(())
    } else {
        Err(CoreError::internal(format!(
            "{program} exited with {}: {}",
            out.code,
            out.stderr.trim()
        )))
    }
}

fn timestamp_hms() -> String {
    let now = time::OffsetDateTime::now_utc();
    format!("{:02}:{:02}:{:02}", now.hour(), now.minute(), now.second())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_key_has_eight_six_digit_groups() {
        let key = generate_recovery_key();
        let parts: Vec<&str> = key.split('-').collect();
        assert_eq!(parts.len(), 8);
        assert!(parts.iter().all(|g| g.len() == 6 && g.chars().all(|c| c.is_ascii_digit())));
    }

    #[test]
    fn grub_cfg_contains_ab_and_recovery_entries() {
        let cfg = render_grub_ab_cfg("feather", 60);
        assert!(cfg.contains("PARTLABEL=feather-a"));
        assert!(cfg.contains("PARTLABEL=feather-b"));
        assert!(cfg.contains("PARTLABEL=feather-recovery"));
        assert!(cfg.contains("consoleblank=60"));
    }

    #[tokio::test]
    async fn copy_and_verify_sha256_roundtrip() {
        let dir = std::env::temp_dir().join(format!("feather-exec-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src.img");
        let dst = dir.join("dst.img");
        let payload = vec![0x5Au8; 128 * 1024];
        std::fs::write(&src, &payload).unwrap();

        let cancel = AtomicBool::new(false);
        let mut last_written = 0;
        let written = copy_with_progress(&src, &dst, &cancel, |w, _, _| last_written = w).await.unwrap();
        assert_eq!(written, payload.len() as u64);
        assert_eq!(last_written, written);

        let h1 = verify_sha256_file(&src).await.unwrap();
        let h2 = verify_sha256_prefix(&dst, written).await.unwrap();
        assert_eq!(h1, h2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn seeds_admin_database_with_argon2_hash() {
        let dir = std::env::temp_dir().join(format!("feather-seed-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("feather.db");

        let mut plan = InstallPlan::default();
        plan.account.username = "alex".into();
        plan.account.password = Some("Super-Secure-Passphrase-99!".into());

        seed_admin_database(&db, &plan).await.unwrap();
        assert!(db.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
