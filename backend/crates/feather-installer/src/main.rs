//! Standalone Feather OS Installer daemon (`feather-installer`).
//!
//! Serves the embedded React installer UI and authenticated installation API on
//! localhost (for the local Wayland kiosk) and optionally on the LAN (gated by
//! the rotating 6-digit pairing code shown on the console).

mod api;
mod assets;
mod disks;
mod executor;
use feather_core::hardware;
mod network_check;
mod pairing;
mod plan;

use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use tracing::info;

use crate::{
    api::InstallerState,
    executor::InstallRunner,
    pairing::{PairingManager, encode_qr},
    plan::InstallPlan,
};

struct Cli {
    bind: SocketAddr,
    image_dir: PathBuf,
    state_dir: PathBuf,
    unattended: Option<PathBuf>,
    require_pairing_local: bool,
    print_console_banner: bool,
}

fn parse_cli() -> Cli {
    let mut args = std::env::args().skip(1);
    let mut bind: SocketAddr = "0.0.0.0:8088".parse().unwrap();
    let mut image_dir = PathBuf::from("/run/live/medium/feather");
    let mut state_dir = PathBuf::from("/run/feather-installer");
    let mut unattended = None;
    let mut require_pairing_local = false;
    let mut print_console_banner = true;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bind" => {
                if let Some(v) = args.next()
                    && let Ok(addr) = v.parse()
                {
                    bind = addr;
                }
            }
            "--image-dir" => {
                if let Some(v) = args.next() {
                    image_dir = PathBuf::from(v);
                }
            }
            "--state-dir" => {
                if let Some(v) = args.next() {
                    state_dir = PathBuf::from(v);
                }
            }
            "--unattended" => {
                if let Some(v) = args.next() {
                    unattended = Some(PathBuf::from(v));
                }
            }
            "--require-pairing-local" => require_pairing_local = true,
            "--no-banner" => print_console_banner = false,
            _ => {}
        }
    }

    Cli {
        bind,
        image_dir,
        state_dir,
        unattended,
        require_pairing_local,
        print_console_banner,
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let cli = parse_cli();
    let _ = std::fs::create_dir_all(&cli.state_dir);

    // Check for an unattended `feather-setup.toml` on the installer medium or CLI path.
    let unattended_candidates = [
        cli.unattended.clone(),
        Some(cli.image_dir.join("feather-setup.toml")),
        Some(cli.image_dir.join("feather-install.toml")),
    ];
    let mut unattended_found = None;
    let mut initial_plan = std::fs::read_to_string(cli.state_dir.join("draft-plan.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<InstallPlan>(&s).ok())
        .unwrap_or_default();

    for path in unattended_candidates.into_iter().flatten() {
        if let Ok(text) = std::fs::read_to_string(&path)
            && let Ok(parsed) = InstallPlan::from_setup_toml(&text)
        {
            info!(path = %path.display(), "loaded unattended setup manifest");
            initial_plan = parsed;
            unattended_found = Some(path.display().to_string());
            break;
        }
    }

    let image_verified = executor::verify_media(&cli.image_dir).await.is_ok();
    let pairing = PairingManager::new();
    let lan_url = format!("http://feather-setup.local:{}", cli.bind.port());

    if cli.print_console_banner {
        let info = pairing.info();
        println!("\n==========================================================");
        println!("  Feather OS Installer v{}", env!("CARGO_PKG_VERSION"));
        println!("  Local:  http://127.0.0.1:{}", cli.bind.port());
        println!("  Remote: {lan_url}");
        println!("  Code:   {}   ({})", info.code_formatted, info.phrase);
        println!("  Code rotates every 10 minutes.");
        if let Some(qr) = encode_qr(&format!("{lan_url}/?code={}", info.code)) {
            println!("\n{}", qr.to_ansi());
        }
        println!("==========================================================\n");
    }

    let runner = InstallRunner::new(cli.image_dir, cli.state_dir.clone());
    let state = Arc::new(InstallerState {
        pairing,
        runner,
        draft_plan: Mutex::new(initial_plan),
        state_dir: cli.state_dir,
        lan_url,
        require_pairing_local: cli.require_pairing_local,
        image_verified,
        unattended_found,
    });

    let app = api::router(state);
    let listener = tokio::net::TcpListener::bind(cli.bind).await?;
    info!(bind = %cli.bind, "Feather Installer listening");
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await?;
    Ok(())
}
