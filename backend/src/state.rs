use std::{
    collections::HashSet,
    ops::Deref,
    sync::{Arc, Mutex},
};

use bollard::Docker;
use sqlx::SqlitePool;
use tokio::sync::watch;

use crate::{
    api::telemetry::Snapshot,
    auth::{Keys, LoginGuard},
    config::Config,
    error::{ApiResult, AppError},
};

/// Shared application state, cheap to clone into every handler.
#[derive(Clone)]
pub struct AppState(Arc<Inner>);

pub struct Inner {
    pub cfg: Config,
    pub db: SqlitePool,
    pub keys: Keys,
    pub login_guard: LoginGuard,
    /// Latest telemetry sample; every WebSocket client subscribes to it.
    pub telemetry: watch::Receiver<Arc<Snapshot>>,
    /// Docker Engine client. `None` when the client could not be configured.
    docker: std::sync::OnceLock<Docker>,
    /// HTTP client for downloading App Store catalogs.
    pub http: reqwest::Client,
    /// Stacks with a compose action in progress, so actions never overlap.
    busy_stacks: Mutex<HashSet<String>>,
    /// Recent SMART readings per disk.
    pub smart_cache: crate::api::storage::SmartCache,
    /// Long-running operations and their output.
    pub jobs: Arc<crate::jobs::Jobs>,
    /// Bound scans and transcodes globally on small home servers.
    pub media_scan: Arc<tokio::sync::Semaphore>,
    pub media_transcode: Arc<tokio::sync::Semaphore>,
    /// Media indexing, metadata, thumbnails and hardware encoding.
    pub media: Arc<crate::media::Engine>,
    /// Network change waiting for confirmation before it is kept.
    pub network_pending: Mutex<Option<crate::api::network::PendingChange>>,
    /// Firewall change waiting for 2-minute confirmation before auto-revert.
    pub firewall_pending: Mutex<Option<crate::api::security::PendingFirewall>>,
    /// Short-lived WebAuthn / Passkey challenges.
    pub passkeys: crate::passkey::PasskeyChallenges,
}

impl AppState {
    pub fn new(
        cfg: Config,
        db: SqlitePool,
        keys: Keys,
        telemetry: watch::Receiver<Arc<Snapshot>>,
        docker: Option<Docker>,
        http: reqwest::Client,
    ) -> Self {
        Self(Arc::new(Inner {
            jobs: Arc::new(crate::jobs::Jobs::new(db.clone())),
            media_scan: Arc::new(tokio::sync::Semaphore::new(1)),
            media_transcode: Arc::new(tokio::sync::Semaphore::new(2)),
            media: Arc::new(crate::media::Engine::new(&cfg)),
            cfg,
            db,
            keys,
            login_guard: LoginGuard::default(),
            telemetry,
            docker: docker.map(std::sync::OnceLock::from).unwrap_or_default(),
            http,
            busy_stacks: Mutex::new(HashSet::new()),
            smart_cache: Default::default(),
            network_pending: Mutex::new(None),
            firewall_pending: Mutex::new(None),
            passkeys: Default::default(),
        }))
    }

    pub fn connect_docker(&self, client: Docker) {
        let _ = self.docker.set(client);
    }

    pub fn docker(&self) -> ApiResult<&Docker> {
        self.docker
            .get()
            .ok_or_else(|| AppError::Unavailable("Docker is not available on this server".into()))
    }

    /// Reserve a stack for a compose action. The guard releases it on drop.
    pub fn lock_stack(&self, name: &str) -> ApiResult<StackGuard> {
        let mut busy = self.busy_stacks.lock().unwrap_or_else(|e| e.into_inner());
        if !busy.insert(name.to_owned()) {
            return Err(AppError::Conflict(format!(
                "another action is already running on {name}"
            )));
        }
        Ok(StackGuard {
            state: self.clone(),
            name: name.to_owned(),
        })
    }
}

pub struct StackGuard {
    state: AppState,
    name: String,
}

impl Drop for StackGuard {
    fn drop(&mut self) {
        self.state
            .busy_stacks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.name);
    }
}

impl Deref for AppState {
    type Target = Inner;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
