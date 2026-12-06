//! `feather` — command-line access to the Feather agent.
//!
//! Runs on the server itself (as root or a member of the `feather` group) and
//! talks to `feather-agent` over its socket, so it obeys the same policy as
//! the web interface.

use std::{path::PathBuf, process::ExitCode, time::Duration};

use feather_core::{
    client::AgentClient,
    policy::{self, HostSystem},
    protocol::{Op, PowerAction},
};

const USAGE: &str = "usage: feather [--socket PATH] <command>

commands:
  ping                       check that the agent is running
  system status              show RAUC A/B boot slots and agent health
  system rollback            switch next boot back to the previous known-good slot
  system mark-good           mark the currently booted slot as healthy
  rescue check [--mark-good] run Feather Rescue boot health checks
  recovery reset-network     restore Feather networkd overrides back to DHCP
  recovery support-bundle    print redacted diagnostic support bundle JSON
  firewall restore           emergency rollback of managed nftables firewall
  power probe                probe hardware chassis, lid, battery & watchdog
  power sensors              probe RAPL CPU package watts & NUT UPS status
  power reboot|poweroff      restart or shut down the server
  virt probe                 probe KVM/libvirt/Incus, GPUs & sysext modules
  updates                    list Debian packages with available updates
  policy-check PROGRAM ARGS  show whether the agent would run a command
  version                    print the version";

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut socket = PathBuf::from(feather_core::DEFAULT_SOCKET);
    if args.first().map(String::as_str) == Some("--socket") {
        if args.len() < 2 {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
        socket = PathBuf::from(args.remove(1));
        args.remove(0);
    }
    let agent = AgentClient::Socket(socket);
    let result = match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["version"] => {
            println!("feather {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        ["ping"] => agent.action(Op::Ping).await.map(|v| println!("agent ok: {v}")),
        ["system", "status"] => agent
            .action(Op::RaucStatus)
            .await
            .map(|v| println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default())),
        ["system", "rollback"] => agent
            .action(Op::RaucMark { action: "active".into(), slot: "other".into() })
            .await
            .map(|_| println!("previous slot marked active for next reboot")),
        ["system", "mark-good"] => agent
            .action(Op::RaucMark { action: "good".into(), slot: "booted".into() })
            .await
            .map(|_| println!("booted slot marked good")),
        ["rescue", "check"] => agent
            .action(Op::RescueHealthCheck { mark_good: false })
            .await
            .map(|v| println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default())),
        ["rescue", "check", "--mark-good"] => agent
            .action(Op::RescueHealthCheck { mark_good: true })
            .await
            .and_then(|v| {
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
                if v["markedGood"] == true { Ok(()) } else { Err(feather_core::CoreError::unavailable("boot slot was not marked good")) }
            }),
        ["recovery", "reset-network"] => agent
            .action(Op::RecoveryResetNetwork)
            .await
            .map(|_| println!("network overrides reset to DHCP")),
        ["recovery", "support-bundle"] => agent
            .action(Op::RecoverySupportBundle)
            .await
            .map(|v| println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default())),
        ["firewall", "restore"] => agent
            .action(Op::FirewallRestore)
            .await
            .map(|_| println!("managed nftables firewall rolled back")),
        ["power", "probe"] => agent
            .action(Op::PowerProbe)
            .await
            .map(|v| println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default())),
        ["power", "sensors"] => agent
            .action(Op::PowerSensorsProbe)
            .await
            .map(|v| println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default())),
        ["virt", "probe"] => agent
            .action(Op::VirtProbe)
            .await
            .map(|v| println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default())),
        ["updates"] => agent
            .run("apt", &["list".into(), "--upgradable".into()], None, Duration::from_secs(120))
            .await
            .map(|out| print!("{}", out.stdout)),
        ["power", action @ ("reboot" | "poweroff")] => {
            let action = if *action == "reboot" { PowerAction::Reboot } else { PowerAction::Poweroff };
            agent.action(Op::Power { action }).await.map(|_| println!("requested"))
        }
        ["policy-check", program, rest @ ..] => {
            let rest: Vec<String> = rest.iter().map(|s| s.to_string()).collect();
            match policy::check(program, &rest, &HostSystem) {
                Ok(()) => println!("allowed"),
                Err(reason) => println!("refused: {reason}"),
            }
            Ok(())
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("feather: {err}");
            ExitCode::FAILURE
        }
    }
}
