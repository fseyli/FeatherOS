//! feather-daemon — the Feather OS system daemon.
//!
//! One binary serves the JSON/WebSocket API under `/api` and the embedded web
//! desktop on ports 8080 (HTTP) and 8443 (HTTPS). Ports 80/443 are left free
//! for websites and reverse proxies hosted on the server.

mod api;
mod assets;
mod auth;
mod catalog;
mod compose;
mod config;
mod db;
mod disks;
mod error;
mod jobs;
mod media;
mod passkey;
mod scheduler;
mod state;
mod sys;
mod tls;
mod totp;
mod zfs;

use std::{net::SocketAddr, time::Duration};

use anyhow::Context;
use axum::{
    Router,
    http::{HeaderName, HeaderValue, header},
};
use axum_server::Handle;
use tower_http::{
    compression::CompressionLayer, set_header::SetResponseHeaderLayer, trace::TraceLayer,
};
use tracing_subscriber::EnvFilter;

const SHUTDOWN_GRACE: Duration = Duration::from_secs(10);

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,tower_http=warn,sqlx=warn")),
        )
        .init();

    if std::env::args().any(|a| a == "--version" || a == "-V") {
        println!("feather-daemon {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    rustls::crypto::ring::default_provider()
        .install_default()
        .map_err(|_| anyhow::anyhow!("failed to install the TLS crypto provider"))?;

    let (cfg, cfg_path) = config::Config::load()?;
    cfg.validate()
        .with_context(|| format!("invalid configuration in {}", cfg_path.display()))?;
    std::fs::create_dir_all(&cfg.data_dir)
        .with_context(|| format!("cannot create data directory {}", cfg.data_dir.display()))?;

    let agent = cfg.agent_client();
    tracing::info!(mode = %agent.describe(), "privileged operations");
    sys::init(agent);

    let pool = db::connect(&cfg).await?;
    let keys = auth::load_or_create_keys(&cfg.data_dir)?;
    let telemetry =
        api::telemetry::spawn_sampler(Duration::from_millis(cfg.telemetry_interval_ms));
    let docker = match docker_client() {
        Ok(client) => match tokio::time::timeout(Duration::from_secs(3), client.negotiate_version()).await {
            Ok(Ok(client)) => Some(client),
            _ => None,
        },
        Err(_) => None,
    };
    let http = reqwest::Client::builder()
        .user_agent(concat!("feather-os/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(300))
        .build()
        .context("cannot build HTTP client")?;
    for dir in [cfg.stacks_dir(), cfg.store_dir()] {
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("cannot create {}", dir.display()))?;
    }

    let state = state::AppState::new(cfg.clone(), pool.clone(), keys, telemetry, docker, http);
    if state.docker().is_err() {
        tracing::warn!("Docker is not ready, retrying in the background");
        let pending = state.clone();
        tokio::spawn(async move {
            let mut delay = 2;
            loop {
                tokio::time::sleep(Duration::from_secs(delay)).await;
                if let Ok(client) = docker_client()
                    && let Ok(Ok(client)) = tokio::time::timeout(Duration::from_secs(3), client.negotiate_version()).await
                {
                    pending.connect_docker(client);
                    break;
                }
                delay = (delay * 2).min(60);
            }
        });
    }
    match state.jobs.recover().await {
        Ok(0) => {}
        Ok(n) => tracing::warn!(jobs = n, "marked jobs from the previous run as interrupted"),
        Err(err) => return Err(anyhow::anyhow!("cannot recover jobs: {err}")),
    }
    api::shares::watch_mounts(state.clone());
    api::storage::spawn_scheduler(state.clone());
    api::network::spawn_proxy_sync(state.clone());
    api::pulse::spawn_recorder(state.clone());
    if let Some(name) = state.cfg.server_name.as_deref() {
        api::telemetry::set_server_name(name);
    }
    api::insights::spawn_folder_sizes(state.clone());
    api::insights::spawn_grab_watcher(state.clone());
    api::insights::spawn_disk_evacuation(state.clone());
    api::legacy::spawn_watcher(state.clone());
    api::insights::spawn_internet_watchdog(state.clone());
    api::phase5::spawn_canary_monitor(state.clone());
    scheduler::spawn(state.clone());
    media::spawn(state.clone());
    api::store::spawn_screenshot_refresh(state.clone());

    let app = Router::new()
        .nest("/api/v1", api::router())
        .nest("/api", api::router())
        // Subsonic-compatible music players expect /rest at the root.
        .nest("/rest", api::subsonic::router())
        .fallback(assets::static_handler)
        .layer(axum::middleware::from_fn(auth::csrf_middleware))
        .layer(CompressionLayer::new())
        .layer(SetResponseHeaderLayer::overriding(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_FRAME_OPTIONS,
            HeaderValue::from_static("DENY"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::REFERRER_POLICY,
            HeaderValue::from_static("same-origin"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static("permissions-policy"),
            HeaderValue::from_static("camera=(), microphone=(), geolocation=()"),
        ))
        .layer(TraceLayer::new_for_http())
        .with_state(state);

    let http_handle = Handle::new();
    let https_handle = Handle::new();
    tokio::spawn({
        let handles = [http_handle.clone(), https_handle.clone()];
        async move {
            shutdown_signal().await;
            tracing::info!("shutdown requested, draining connections");
            for handle in handles {
                handle.graceful_shutdown(Some(SHUTDOWN_GRACE));
            }
        }
    });

    tracing::info!(addr = %cfg.http_bind, "web desktop listening (HTTP)");
    let http = axum_server::bind(cfg.http_bind)
        .handle(http_handle)
        .serve(app.clone().into_make_service_with_connect_info::<SocketAddr>());

    if cfg.https_enabled {
        let tls = tls::load_or_generate(&cfg).await?;
        tracing::info!(addr = %cfg.https_bind, "web desktop listening (HTTPS)");
        let https = axum_server::bind_rustls(cfg.https_bind, tls)
            .handle(https_handle)
            .serve(app.into_make_service_with_connect_info::<SocketAddr>());
        tokio::try_join!(http, https).context("server error")?;
    } else {
        http.await.context("server error")?;
    }

    pool.close().await;
    tracing::info!("feather-daemon stopped");
    Ok(())
}

fn docker_client() -> anyhow::Result<bollard::Docker> {
    let docker_conn = {
        #[cfg(unix)]
        {
            if matches!(sys::agent()?, feather_core::client::AgentClient::Embedded(_)) {
                bollard::Docker::connect_with_local_defaults()
            } else {
                bollard::Docker::connect_with_unix("/run/feather/docker-proxy.sock",120,bollard::API_DEFAULT_VERSION)
            }
        }
        #[cfg(not(unix))]
        {
            bollard::Docker::connect_with_local_defaults()
        }
    };
    Ok(docker_conn?)
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            tracing::error!(error = %err, "cannot listen for Ctrl+C");
            std::future::pending::<()>().await;
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(err) => {
                tracing::error!(error = %err, "cannot listen for SIGTERM");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}
