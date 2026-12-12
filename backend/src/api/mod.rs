mod access;
pub mod approvals;
pub mod automation;
pub mod buddy;
pub mod backups;
pub mod cloud_update;
pub mod compute;
pub mod devices;
pub mod docker;
pub mod doctor;
pub mod family;
pub mod file_extras;
pub mod files;
pub mod gallery;
pub mod gallery_share;
pub mod insights;
pub mod jobs;
pub mod legacy;
pub mod media;
pub mod movies;
pub mod music;
pub mod subsonic;
pub mod network;
pub mod peerdrop;
pub mod phase5;
pub mod profile;
pub mod reclaim;
pub mod pulse;
pub mod security;
pub mod shares;
pub mod stacks;
pub mod storage;
pub mod storage_advanced;
pub mod store;
pub mod sync;
pub mod system;
pub mod telemetry;
pub mod terminal;
pub mod updates_recovery;

use axum::{
    Json, Router,
    routing::{get, post},
};
use serde_json::{Value, json};

use crate::{auth, error::AppError, state::AppState};

/// Every route under `/api`. Handlers that take an [`auth::AuthUser`]
/// argument require a signed-in session; changes require an administrator.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/health", get(health))
        .route("/openapi.json", get(openapi))
        // Jobs
        .route("/jobs", get(jobs::list))
        .route("/jobs/{id}", get(jobs::get))
        .route("/jobs/{id}/events", get(jobs::events))
        .route("/jobs/{id}/cancel", post(jobs::cancel))
        .nest("/media/gallery", gallery::router())
        .nest("/media/music", music::router())
        .nest("/media/movies", movies::router())
        .nest("/public/gallery", gallery_share::public_router())
        .nest("/media", media::router())
        // Accounts, 2FA, passkeys, sessions, API tokens, RBAC users
        .route("/auth/status", get(auth::status))
        .route("/auth/setup", post(auth::setup))
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/me", get(auth::me))
        .route("/auth/password", post(auth::change_password))
        .route("/auth/profile", get(profile::profile))
        .route("/auth/approvals/{id}", get(approvals::status))
        .route("/auth/phone-approval", get(approvals::get_settings).put(approvals::set_settings))
        .route(
            "/auth/avatar",
            axum::routing::put(profile::upload).delete(profile::remove).layer(axum::extract::DefaultBodyLimit::max(profile::MAX_AVATAR_UPLOAD)),
        )
        .route("/auth/avatar/{id}", get(profile::picture))
        .route("/auth/totp/setup", post(auth::totp_setup))
        .route("/auth/totp/enable", post(auth::totp_enable))
        .route("/auth/totp/disable", post(auth::totp_disable))
        .route("/auth/sessions", get(auth::list_sessions))
        .route("/auth/sessions/{id}", axum::routing::delete(auth::revoke_session))
        .route("/auth/tokens", get(auth::list_tokens).post(auth::create_token))
        .route("/auth/tokens/{id}", axum::routing::delete(auth::revoke_token))
        // Companion Client Device Registry & SHA-256 Delta Sync (Wave 4)
        .route("/auth/device-token", post(devices::issue_device_token))
        .route("/auth/device-tokens", get(devices::list_devices))
        .route("/auth/device-token/{id}", axum::routing::delete(devices::revoke_device))
        .route("/auth/device-token/{id}/report", get(family::device_report))
        .route("/auth/device-token/{id}/lost", post(family::mark_lost))
        .route("/device/status", get(family::device_status))
        .route("/device/wiped", post(family::device_wiped))
        .route("/presence", post(family::presence))
        .route("/clipboard", get(family::clipboard_list).post(family::clipboard_push).layer(axum::extract::DefaultBodyLimit::max(6 * 1024 * 1024)))
        .route("/clipboard/settings", axum::routing::put(family::clipboard_settings))
        .route("/handoff", get(family::handoff_get).put(family::handoff_put).delete(family::handoff_take))
        .route("/legacy", get(legacy::get_plan).put(legacy::put_plan))
        .route("/legacy/fine", post(legacy::im_fine))
        .route("/legacy/contacts", post(legacy::add_contact))
        .route("/legacy/contacts/{id}", axum::routing::delete(legacy::remove_contact))
        .route("/legacy/dry-run", get(legacy::dry_run))
        .route("/legacy/browse", get(legacy::browse))
        .route("/legacy/download", get(legacy::download))
        .route("/buddies", get(buddy::list).post(buddy::create))
        .route("/buddies/{id}", axum::routing::delete(buddy::remove))
        .route("/buddy/{id}/", axum::routing::any(buddy::rest_root))
        .route("/buddy/{id}/{*rest}", axum::routing::any(buddy::rest).layer(axum::extract::DefaultBodyLimit::max(512 * 1024 * 1024)))
        .route("/sync/check", post(sync::check_delta))
        .route("/approvals", get(approvals::pending))
        .route("/approvals/{id}", post(approvals::decide))
        .route(
            "/sync/upload",
            post(sync::upload_file).layer(axum::extract::DefaultBodyLimit::max(sync::MAX_SYNC_UPLOAD)),
        )
        .route(
            "/sync/chunk",
            get(sync::chunk_status).put(sync::upload_chunk).layer(axum::extract::DefaultBodyLimit::max(sync::MAX_SYNC_CHUNK)),
        )
        .route(
            "/sync/inbox",
            post(sync::upload_inbox).layer(axum::extract::DefaultBodyLimit::max(sync::MAX_SYNC_UPLOAD)),
        )
        // PeerDrop: device-to-device transfers relayed by the server
        .route("/peerdrop/devices", get(peerdrop::devices))
        .route(
            "/peerdrop/send",
            post(peerdrop::send).layer(axum::extract::DefaultBodyLimit::max(sync::MAX_SYNC_UPLOAD)),
        )
        .route("/peerdrop/inbox", get(peerdrop::inbox))
        .route("/peerdrop/recent", get(peerdrop::recent))
        .route("/peerdrop/files/{id}", get(peerdrop::download))
        .route("/peerdrop/files/{id}/ack", post(peerdrop::ack))
        .route("/auth/passkeys", get(auth::list_passkeys))
        .route("/auth/passkeys/{id}", axum::routing::delete(auth::delete_passkey))
        .route("/auth/passkeys/register/start", post(auth::passkey_register_start))
        .route("/auth/passkeys/register/finish", post(auth::passkey_register_finish))
        .route("/auth/passkeys/login/start", post(auth::passkey_login_start))
        .route("/auth/passkeys/login/finish", post(auth::passkey_login_finish))
        .route("/auth/users", get(auth::list_users).post(auth::create_user))
        .route(
            "/auth/users/{id}",
            axum::routing::patch(auth::update_user_role).delete(auth::delete_user),
        )
        // First-boot OOBE, firewall, exposure monitor, audit log, power profile
        .route("/oobe", get(security::oobe_status))
        .route("/oobe/dismiss", post(security::oobe_dismiss))
        .route("/oobe/complete/{step}", post(security::oobe_complete_step))
        .route("/security/firewall", get(security::get_firewall).put(security::update_firewall))
        .route("/security/firewall/confirm", post(security::confirm_firewall))
        .route("/security/exposure", get(security::exposure_monitor))
        .route("/security/audit", get(security::audit_log))
        .route("/system/power/profile", get(security::get_power_profile).put(security::save_power_profile))
        // Telemetry
        .route("/telemetry/snapshot", get(telemetry::snapshot))
        .route("/telemetry/ws", get(telemetry::ws))
        // Docker engine
        .route("/docker/info", get(docker::info))
        .route("/docker/containers", get(docker::containers))
        .route("/docker/containers/{id}", get(docker::inspect).delete(docker::remove_container))
        .route("/docker/containers/{id}/logs", get(docker::logs))
        .route("/docker/containers/{id}/{action}", post(docker::container_action))
        .route("/docker/images", get(docker::images))
        .route("/docker/images/pull", get(docker::pull))
        .route("/docker/images/{id}", axum::routing::delete(docker::remove_image))
        // Compose stacks (installed apps)
        .route("/stacks", get(stacks::list))
        .route("/stacks/preview-permissions", post(stacks::preview_permissions))
        .route("/stacks/{name}", get(stacks::get).put(stacks::save).delete(stacks::remove))
        .route("/stacks/{name}/validate", post(stacks::validate))
        .route("/stacks/{name}/run", get(stacks::run))
        .route("/stacks/{name}/security", get(stacks::security_info))
        .route("/stacks/{name}/export-bundle", get(stacks::export_bundle))
        .route("/stacks/{name}/rollback/{rev_id}", post(stacks::rollback_revision))
        .route("/stacks/{name}/limits", post(stacks::set_limits))
        .route("/stacks/{name}/pin-digests", post(stacks::pin_digests))
        // App Store
        .route("/store/sources", get(store::sources).post(store::add_source))
        .route("/store/sources/{id}", axum::routing::delete(store::remove_source))
        .route("/store/sources/{id}/sync", post(store::sync))
        .route("/store/apps", get(store::apps))
        .route("/store/apps/{source}/{app}", get(store::app_detail))
        .route("/store/icon/{source}/{app}", get(store::icon))
        .route("/store/templates", post(store::add_template))
        .route("/store/templates/{app}", axum::routing::delete(store::remove_template))
        .route("/store/install", post(store::install))
        // Disks and ZFS
        .route("/storage/disks", get(storage::list_disks))
        .route("/storage/zfs", get(storage::zfs_overview))
        .route("/storage/pools", post(storage::create_pool))
        .route("/storage/pools/{name}", axum::routing::delete(storage::destroy_pool))
        .route("/storage/pools/{name}/scrub", post(storage::scrub_pool))
        .route("/storage/pools/importable", get(storage_advanced::importable_pools))
        .route("/storage/pools/import", post(storage_advanced::import_pool))
        .route("/storage/pools/{name}/export", post(storage_advanced::export_pool))
        .route("/storage/pools/{name}/replace", post(storage_advanced::replace_disk))
        .route("/storage/pools/{name}/expand", post(storage_advanced::expand_pool))
        .route("/storage/volumes", get(storage_advanced::list_volumes).post(storage_advanced::create_volume))
        .route("/storage/volumes/{id}", axum::routing::delete(storage_advanced::delete_volume))
        .route("/storage/volumes/{id}/unlock", post(storage_advanced::unlock_volume))
        .route("/storage/volumes/{id}/lock", post(storage_advanced::lock_volume))
        .route(
            "/storage/datasets",
            post(storage::create_dataset).patch(storage::update_dataset).delete(storage::destroy_dataset),
        )
        .route("/storage/snapshots", post(storage::create_snapshot).delete(storage::destroy_snapshot))
        .route("/storage/snapshots/rollback", post(storage::rollback_snapshot))
        .route("/storage/schedules", get(storage::schedules).put(storage::save_schedule))
        .route("/storage/schedules/{id}", axum::routing::delete(storage::delete_schedule))
        // Network shares
        .route("/shares", get(shares::list).post(shares::create))
        .route("/shares/{id}", axum::routing::put(shares::update).delete(shares::remove))
        .route("/shares/users", get(shares::smb_users).post(shares::set_smb_user))
        .route("/shares/users/{name}", axum::routing::delete(shares::remove_smb_user))
        // File manager
        .route("/files/list", get(files::list))
        .route("/files/bookmarks", get(file_extras::bookmarks).put(file_extras::save_bookmark))
        .route("/files/mkdir", post(files::mkdir))
        .route("/files/rename", post(files::rename))
        .route("/files/transfer", post(files::transfer))
        .route("/files/delete", post(files::delete))
        .route("/files/chmod", post(files::chmod))
        .route("/files/extract", post(files::extract))
        .route(
            "/files/upload",
            get(files::upload_status)
                .put(files::upload_chunk)
                .layer(axum::extract::DefaultBodyLimit::max(files::MAX_CHUNK)),
        )
        .route("/files/download", get(files::download))
        .route("/files/probe", get(files::probe))
        .route("/files/stream", get(files::stream))
        // Files Advanced: Recycle Bin, Snapshots & Public Share Links (M7)
        .route("/files/trash", get(file_extras::list_trash).post(file_extras::move_to_trash))
        .route("/files/trash/empty", post(file_extras::empty_trash))
        .route("/files/trash/{id}/restore", post(file_extras::restore_trash))
        .route("/files/trash/{id}", axum::routing::delete(file_extras::purge_trash_item))
        .route("/files/snapshots", get(file_extras::list_path_snapshots))
        .route("/files/compress", post(file_extras::compress_files))
        .route("/files/links", get(file_extras::list_links).post(file_extras::create_link))
        .route("/files/links/{id}", axum::routing::delete(file_extras::delete_link))
        .route("/share/{token}", get(file_extras::download_shared).post(file_extras::download_shared))
        // Terminal
        .route("/terminal", get(terminal::ws))
        // Network
        .route("/network", get(network::overview))
        .route("/network/interfaces/{name}", axum::routing::put(network::configure_interface))
        .route("/network/confirm", get(network::confirm).post(network::confirm))
        .route("/network/proxy", get(network::proxy).post(network::add_route))
        .route("/network/proxy/settings", axum::routing::put(network::proxy_settings))
        .route("/network/proxy/{id}", axum::routing::put(network::update_route).delete(network::delete_route))
        .route("/network/vpn", get(network::vpn))
        .route("/network/tailscale", post(network::tailscale))
        .route("/network/wireguard", post(network::add_wireguard))
        .route("/network/wireguard/{name}", axum::routing::delete(network::remove_wireguard))
        .route("/network/wireguard/{name}/{action}", post(network::wireguard_action))
        // Feather Time backups (M5)
        .route("/backups/overview", get(backups::overview))
        .route("/backups/destinations", post(backups::create_destination))
        .route("/backups/destinations/{id}", axum::routing::delete(backups::delete_destination))
        .route("/backups/destinations/{id}/verify", get(backups::verify_destination))
        .route("/backups/destinations/{id}/drill", get(backups::drill_destination))
        .route("/backups/destinations/{id}/snapshots", get(backups::list_snapshots))
        .route("/backups/destinations/{id}/restore", get(backups::restore_snapshot))
        .route("/backups/jobs", post(backups::create_job))
        .route(
            "/backups/jobs/{id}",
            axum::routing::patch(backups::toggle_job).delete(backups::delete_job),
        )
        .route("/backups/jobs/{id}/run", get(backups::run_job))
        .route("/backups/recovery-bundle", post(backups::export_recovery_bundle))
        .route("/backups/recovery-bundle/inspect", post(backups::inspect_recovery_bundle))
        // Feather Pulse history, power/UPS, events & alert channels (M6)
        .route("/system/compatibility", get(system::compatibility))
        .route("/pulse/volumes", get(pulse::volume_forecasts).put(pulse::set_volume_threshold))
        .route("/stacks/{name}/coverage", get(stacks::recovery_coverage))
        .route("/stacks/{name}/image-preview", get(stacks::image_preview))
        .route("/stacks/{name}/preview", post(stacks::preview_changes))
        .route("/pulse/history", get(pulse::history))
        .route("/pulse/export", get(pulse::export_csv))
        .route("/pulse/power", get(pulse::power_sensors))
        .route("/pulse/events", get(pulse::list_events))
        .route("/pulse/events/{id}/ack", post(pulse::ack_event))
        .route("/pulse/events/ack-all", post(pulse::ack_all_events))
        .route("/pulse/channels", get(pulse::list_channels).post(pulse::create_channel))
        .route(
            "/pulse/channels/{id}",
            axum::routing::patch(pulse::toggle_channel).delete(pulse::delete_channel),
        )
        .route("/pulse/channels/{id}/test", post(pulse::test_channel))
        // Feather Doctor deterministic rules & reversible fix plans (M6)
        .route("/doctor/report", get(doctor::report))
        .route("/doctor/diagnose", post(doctor::diagnose))
        .route("/doctor/fix", post(doctor::apply_fix))
        // Compute & Virtualization (KVM/libvirt, GPU, sysext) (M8)
        .route("/compute/overview", get(compute::overview))
        .route("/compute/vms", post(compute::create_vm))
        .route("/compute/vms/{name}", axum::routing::delete(compute::delete_vm))
        .route("/compute/vms/{name}/{action}", post(compute::vm_action))
        .route("/compute/sysext/{name}", post(compute::toggle_sysext))
        // Feather Flow, Mesh, Blueprints & Migration Center (M8)
        .route("/flows", get(automation::list_flows).post(automation::create_flow))
        .route(
            "/flows/{id}",
            axum::routing::patch(automation::toggle_flow).delete(automation::delete_flow),
        )
        .route("/flows/{id}/run", post(automation::run_flow))
        .route("/mesh/peers", get(automation::list_peers).post(automation::add_peer))
        .route("/mesh/pairing-token", post(automation::create_pairing_bundle))
        .route("/mesh/peers/{id}", axum::routing::delete(automation::delete_peer))
        .route("/mesh/peers/{id}/ping", post(automation::ping_peer))
        .route("/blueprints", get(automation::list_blueprints).post(automation::create_blueprint))
        .route("/blueprints/{id}", axum::routing::delete(automation::delete_blueprint))
        .route("/blueprints/{id}/diff", get(automation::diff_blueprint))
        .route("/migration/scan", post(automation::migration_scan))
        .route("/migration/apply", post(automation::migration_apply))
        // M9 (Spec Phase 5): Trust Panel, Energy/Maintenance, Tripwires, Tiering, HA, Lab & Local AI
        .route("/trust/summary", get(phase5::trust_summary))
        .route("/phase5/energy", get(phase5::get_energy).put(phase5::update_energy))
        .route("/phase5/canaries", get(phase5::list_canaries).post(phase5::plant_canary))
        .route("/phase5/canaries/verify", post(phase5::verify_canaries))
        .route("/phase5/canaries/{id}", axum::routing::delete(phase5::delete_canary))
        .route("/phase5/tiering", get(phase5::list_tier_policies).post(phase5::create_tier_policy))
        .route("/phase5/tiering/{id}", axum::routing::delete(phase5::delete_tier_policy))
        .route("/phase5/tiering/{id}/run", post(phase5::run_tier_policy))
        .route("/phase5/ha", get(phase5::list_ha).post(phase5::create_ha))
        .route("/phase5/ha/{id}", axum::routing::delete(phase5::delete_ha))
        .route("/phase5/ha/{id}/sync", post(phase5::sync_ha))
        .route("/phase5/lab", get(phase5::list_lab))
        .route("/phase5/lab/clone", post(phase5::clone_sandbox))
        .route("/phase5/lab/{id}", axum::routing::delete(phase5::delete_sandbox))
        .route("/phase5/lab/{id}/promote", post(phase5::promote_sandbox))
        .route("/phase5/ai", get(phase5::local_ai_status))
        // System & M4 A/B updates + Cloud Self-Update + Recovery
        .route("/system/power", post(system::power))
        .route("/system/restart-report", get(insights::restart_report))
        .route("/system/restart-report/dismiss", post(insights::dismiss_restart_report))
        .route("/insights/storage", get(insights::storage))
        .route("/insights/protection", get(insights::protection).put(insights::set_mark))
        .route("/insights/grab-and-go", get(insights::grab_status).post(insights::grab_setup))
        .route("/insights/grab-and-go/eject", post(insights::grab_eject))
        .route("/insights/share-receipts", get(insights::share_receipts))
        .route("/insights/duplicates", get(reclaim::results))
        .route("/insights/duplicates/scan", post(reclaim::scan))
        .route("/insights/duplicates/resolve", post(reclaim::resolve))
        .route("/insights/internet", get(insights::internet).put(insights::internet_settings))
        .route("/insights/internet/report", get(insights::internet_report))
        .route("/system/updates", get(system::updates))
        .route("/system/updates/run", get(system::run_updates))
        .route("/system/cloud-update", get(cloud_update::overview))
        .route("/system/cloud-update/config", axum::routing::put(cloud_update::save_config))
        .route("/system/cloud-update/check", post(cloud_update::check_now))
        .route(
            "/system/cloud-update/upload",
            post(cloud_update::upload_package)
                .layer(axum::extract::DefaultBodyLimit::max(cloud_update::MAX_UPDATE_ARCHIVE)),
        )
        .route("/system/cloud-update/apply", get(cloud_update::apply_update))
        .route("/system/cloud-update/rollback", get(cloud_update::rollback_update))
        .route("/system/ab-updates", get(updates_recovery::get_ab_updates))
        .route("/system/ab-updates/settings", axum::routing::put(updates_recovery::save_ab_settings))
        .route("/system/ab-updates/install", get(updates_recovery::install_ab_bundle))
        .route("/system/ab-updates/rollback", post(updates_recovery::rollback_slot))
        .route("/system/ab-updates/mark-good", post(updates_recovery::mark_slot_good))
        .route("/recovery/rescue-check", post(updates_recovery::rescue_check))
        .route("/recovery/reset-network", post(updates_recovery::reset_network))
        .route("/recovery/support-bundle", post(updates_recovery::export_support_bundle))
        .fallback(not_found)
}

/// Close a WebSocket cleanly: send a close frame, then wait (briefly) for the
/// client's reply. Dropping the connection right after the last message can
/// lose frames that are still buffered, which the browser sees as code 1006.
pub async fn close_gracefully(mut socket: axum::extract::ws::WebSocket) {
    let _ = socket.send(axum::extract::ws::Message::Close(None)).await;
    let _ = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while let Some(Ok(_)) = socket.recv().await {}
    })
    .await;
}

/// Same as [`close_gracefully`] for a socket split into sink and reader task.
pub async fn close_split(
    mut sink: futures_util::stream::SplitSink<axum::extract::ws::WebSocket, axum::extract::ws::Message>,
    reader: tokio::task::JoinHandle<()>,
) {
    use futures_util::SinkExt;
    let _ = sink.close().await;
    let abort = reader.abort_handle();
    if tokio::time::timeout(std::time::Duration::from_secs(3), reader).await.is_err() {
        abort.abort();
    }
}

/// Service health and how privileged operations are performed.
#[utoipa::path(get, path = "/api/v1/health", tag = "system", responses((status = 200, description = "the service is up")))]
async fn health() -> Json<Value> {
    let agent = crate::sys::agent().map(|a| a.describe()).unwrap_or_else(|_| "none".into());
    Json(json!({ "status": "ok", "version": env!("CARGO_PKG_VERSION"), "agent": agent }))
}

#[derive(utoipa::OpenApi)]
#[openapi(
    info(
        title = "Feather OS API",
        version = "0.5.0",
        description = "Versioned API of the Feather OS server daemon (web desktop, CLI, and Feather Windows/Android companion clients)."
    ),
    paths(
        health,
        auth::setup, auth::login, auth::me, auth::status,
        jobs::events,
        sync::chunk_status, sync::upload_chunk,
        backups::overview, backups::create_job, backups::run_job,
        cloud_update::overview, cloud_update::check_now, cloud_update::apply_update, cloud_update::rollback_update,
        jobs::list,
        jobs::get,
        jobs::cancel,
        devices::issue_device_token,
        devices::list_devices,
        devices::revoke_device,
        sync::check_delta,
        sync::upload_file,
    ),
    components(schemas(
        auth::Credentials, auth::LoginResult, auth::AuthUser, auth::StatusResponse,
        backups::BackupsOverview, backups::BackupDestination, backups::BackupJob, backups::BackupRun,
        backups::ReadinessFactor, backups::RecoveryReadiness, backups::DayBucket, backups::CreateJobBody,
        cloud_update::CloudUpdateOverview, cloud_update::CloudUpdateConfig, cloud_update::CloudCheckResult,
        crate::jobs::Job,
        crate::jobs::LogLine,
        jobs::JobDetail,
        devices::IssueDeviceTokenBody,
        devices::CompanionDevice,
        devices::IssuedDeviceToken,
        sync::SyncFileManifest,
        sync::SyncCheckBody,
        sync::SyncCheckResponse,
    )),
    tags(
        (name = "system", description = "Service status and health"),
        (name = "jobs", description = "Long-running operations and cancellation"),
        (name = "companion", description = "Feather Windows/Android device pairing and SHA-256 delta sync")
    )
)]
struct ApiDoc;

/// OpenAPI description of the documented endpoints.
async fn openapi() -> Json<utoipa::openapi::OpenApi> {
    Json(<ApiDoc as utoipa::OpenApi>::openapi())
}

async fn not_found() -> AppError {
    AppError::NotFound
}
