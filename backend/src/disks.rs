//! Re-export Feather's shared disk & SMART parser from `feather-core`.

pub use feather_core::disks::{Disk, SmartSummary, parse_lsblk, parse_smart};
