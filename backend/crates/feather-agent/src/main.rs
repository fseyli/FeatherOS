//! feather-agent — the only Feather process that runs as root.
//!
//! It listens on a Unix socket (`/run/feather/agent.sock`, mode 0660, group
//! `feather`) and performs typed, policy-checked operations for the
//! unprivileged web service. Peers are identified by kernel credentials
//! (SO_PEERCRED): only root and the `feather` service account may connect.
//! Every operation is logged with the caller's uid.

#[cfg(unix)]
mod docker_proxy;
#[cfg(unix)]
mod server;

#[cfg(unix)]
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    use tracing_subscriber::EnvFilter;
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();
    if std::env::args().any(|a| a == "--version" || a == "-V") {
        println!("feather-agent {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("--guard-storage") {
        feather_core::volumes::refresh(true).await?;
        return Ok(());
    }
    server::run(server::Options::from_args()?).await
}

#[cfg(not(unix))]
fn main() {
    eprintln!("feather-agent runs on Linux only. On this system the web service uses embedded mode.");
    std::process::exit(2);
}
