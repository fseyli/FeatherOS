//! Feather OS core: everything the unprivileged web service and the root
//! `feather-agent` must agree on.
//!
//! The web service never runs privileged commands itself. It sends typed
//! [`protocol::Op`]s to the agent, which re-validates every one of them with
//! [`policy`] and the validators in [`names`], [`shares`], [`networkd`] and
//! [`wireguard`] before acting. The same executor ([`ops::execute`]) also runs
//! in-process ("embedded mode") for development machines without an agent, so
//! both paths apply identical rules.

pub mod backup;
pub mod boot_report;
pub mod client;
pub mod disks;
pub mod docker_policy;
pub mod doctor;
pub mod durable;
pub mod error;
pub mod exec;
pub mod firewall;
pub mod grab;
pub mod migration;
pub mod names;
pub mod networkd;
pub mod ops;
pub mod policy;
pub mod hardware;
pub mod power;
pub mod power_sensors;
pub mod protocol;
pub mod pty;
pub mod self_update;
pub mod shares;
pub mod storage_adapters;
pub mod updates;
pub mod virt;
pub mod volumes;
pub mod wire;
pub mod wireguard;

pub use error::{CoreError, ErrorKind};

/// Default location of the agent's socket.
pub const DEFAULT_SOCKET: &str = "/run/feather/agent.sock";
/// Protocol version; the agent refuses clients with a different major version.
pub const PROTOCOL_VERSION: u32 = 1;
