//! OpenZFS: parsing `zpool`/`zfs` output and validating names.
//!
//! Scripted output (`-H -p`: tab-separated, exact numbers) is used wherever
//! the tools offer it; `zpool status` has no scripted form, so its stable text
//! layout is parsed.

use serde::Serialize;

// ---------------------------------------------------------------------------
// Names
// ---------------------------------------------------------------------------

const RESERVED_POOL_NAMES: [&str; 8] = ["mirror", "raidz", "spare", "log", "cache", "draid", "special", "dedup"];

fn component_ok(part: &str) -> bool {
    !part.is_empty()
        && part != "."
        && part != ".."
        && part.len() <= 128
        && part.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
}

pub fn valid_pool_name(name: &str) -> bool {
    name.len() <= 63
        && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && component_ok(name)
        && !RESERVED_POOL_NAMES.iter().any(|r| name.starts_with(r))
        && !(name.len() > 1 && name.starts_with('c') && name[1..2].chars().all(|c| c.is_ascii_digit()))
}

/// `pool/child/grandchild`.
pub fn valid_dataset_name(name: &str) -> bool {
    let mut parts = name.split('/');
    parts.next().is_some_and(valid_pool_name) && parts.all(component_ok) && name.len() <= 255
}

/// `pool/dataset@snapshot`.
pub fn valid_snapshot_name(name: &str) -> bool {
    match name.split_once('@') {
        Some((dataset, snap)) => valid_dataset_name(dataset) && component_ok(snap),
        None => false,
    }
}

// ---------------------------------------------------------------------------
// zpool list -Hp
// ---------------------------------------------------------------------------

pub const POOL_LIST_ARGS: [&str; 4] = ["list", "-Hp", "-o", "name,size,allocated,free,fragmentation,capacity,health,dedupratio"];

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PoolUsage {
    pub name: String,
    pub size: u64,
    pub allocated: u64,
    pub free: u64,
    pub fragmentation: Option<u64>,
    pub capacity: u64,
    pub health: String,
}

fn num(field: &str) -> Option<u64> {
    field.trim().trim_end_matches(['%', 'x']).split('.').next()?.parse().ok()
}

pub fn parse_pool_list(text: &str) -> Vec<PoolUsage> {
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() < 7 {
                return None;
            }
            Some(PoolUsage {
                name: f[0].to_owned(),
                size: num(f[1]).unwrap_or(0),
                allocated: num(f[2]).unwrap_or(0),
                free: num(f[3]).unwrap_or(0),
                fragmentation: num(f[4]),
                capacity: num(f[5]).unwrap_or(0),
                health: f[6].to_owned(),
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// zpool status -P
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Vdev {
    pub name: String,
    pub state: String,
    pub read_errors: u64,
    pub write_errors: u64,
    pub checksum_errors: u64,
    pub note: Option<String>,
    pub children: Vec<Vdev>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PoolStatus {
    pub name: String,
    pub state: String,
    pub status: Option<String>,
    pub action: Option<String>,
    pub scan: Option<String>,
    pub errors: Option<String>,
    /// Top-level vdevs plus `logs`, `cache`, `spares` groups.
    pub vdevs: Vec<Vdev>,
}

impl PoolStatus {
    pub fn scrubbing(&self) -> bool {
        self.scan.as_deref().is_some_and(|s| s.contains("in progress"))
    }
}

fn indent_of(line: &str) -> usize {
    // zpool status indents the config block with a tab, then 2 spaces per level.
    let rest = line.trim_start_matches('\t');
    rest.len() - rest.trim_start_matches(' ').len()
}

pub fn parse_pool_status(text: &str) -> Vec<PoolStatus> {
    let mut pools = Vec::new();
    let mut current: Option<PoolStatus> = None;
    let mut field: Option<&'static str> = None;
    let mut in_config = false;
    // Stack of (indent, vdev) while reading the config tree.
    let mut stack: Vec<(usize, Vdev)> = Vec::new();

    fn close_to(stack: &mut Vec<(usize, Vdev)>, indent: usize, pool: &mut PoolStatus) {
        while let Some((level, _)) = stack.last() {
            if *level < indent {
                break;
            }
            let (_, node) = stack.pop().expect("checked non-empty");
            match stack.last_mut() {
                Some((_, parent)) => parent.children.push(node),
                None => pool.vdevs.push(node),
            }
        }
    }

    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(name) = trimmed.strip_prefix("pool:") {
            if let Some(mut done) = current.take() {
                close_to(&mut stack, 0, &mut done);
                pools.push(done);
            }
            current = Some(PoolStatus { name: name.trim().to_owned(), ..Default::default() });
            in_config = false;
            field = None;
            continue;
        }
        let Some(pool) = current.as_mut() else { continue };

        if in_config {
            if trimmed.is_empty() {
                if !stack.is_empty() || !pool.vdevs.is_empty() {
                    close_to(&mut stack, 0, pool);
                    in_config = false;
                }
                continue;
            }
            if trimmed.starts_with("NAME") && trimmed.contains("STATE") {
                continue;
            }
            let indent = indent_of(line);
            let cols: Vec<&str> = trimmed.split_whitespace().collect();
            let name = cols[0].to_owned();
            let is_group = matches!(name.as_str(), "logs" | "cache" | "spares" | "special" | "dedup");
            let vdev = Vdev {
                name,
                state: cols.get(1).copied().unwrap_or(if is_group { "" } else { "UNKNOWN" }).to_owned(),
                read_errors: cols.get(2).and_then(|c| num(c)).unwrap_or(0),
                write_errors: cols.get(3).and_then(|c| num(c)).unwrap_or(0),
                checksum_errors: cols.get(4).and_then(|c| num(c)).unwrap_or(0),
                note: (cols.len() > 5).then(|| cols[5..].join(" ")),
                children: Vec::new(),
            };
            close_to(&mut stack, indent, pool);
            stack.push((indent, vdev));
            continue;
        }

        if let Some((key, value)) = trimmed.split_once(':') {
            let key_known = match key {
                "state" => Some("state"),
                "status" => Some("status"),
                "action" => Some("action"),
                "scan" => Some("scan"),
                "errors" => Some("errors"),
                "config" => {
                    in_config = true;
                    None
                }
                "see" | "id" | "remove" | "checkpoint" => Some("ignore"),
                _ => None,
            };
            if key == "config" {
                field = None;
                continue;
            }
            if let Some(k) = key_known {
                field = Some(k);
                let value = value.trim().to_owned();
                match k {
                    "state" => pool.state = value,
                    "status" => pool.status = Some(value),
                    "action" => pool.action = Some(value),
                    "scan" => pool.scan = Some(value),
                    "errors" => pool.errors = Some(value),
                    _ => {}
                }
                continue;
            }
        }
        // Continuation line of a multi-line field.
        if !trimmed.is_empty() {
            let target = match field {
                Some("status") => pool.status.as_mut(),
                Some("action") => pool.action.as_mut(),
                Some("scan") => pool.scan.as_mut(),
                _ => None,
            };
            if let Some(text) = target {
                text.push(' ');
                text.push_str(trimmed);
            }
        }
    }
    if let Some(mut done) = current {
        close_to(&mut stack, 0, &mut done);
        pools.push(done);
    }
    pools
}

// ---------------------------------------------------------------------------
// zfs list -Hp
// ---------------------------------------------------------------------------

pub const DATASET_LIST_ARGS: [&str; 6] = [
    "list",
    "-Hp",
    "-t",
    "filesystem,volume",
    "-o",
    "name,used,available,referenced,mountpoint,compression,compressratio,quota,type",
];

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Dataset {
    pub name: String,
    pub used: u64,
    pub available: u64,
    pub referenced: u64,
    pub mountpoint: Option<String>,
    pub compression: String,
    pub compress_ratio: String,
    pub quota: Option<u64>,
    pub kind: String,
}

pub fn parse_datasets(text: &str) -> Vec<Dataset> {
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() < 9 {
                return None;
            }
            Some(Dataset {
                name: f[0].to_owned(),
                used: num(f[1]).unwrap_or(0),
                available: num(f[2]).unwrap_or(0),
                referenced: num(f[3]).unwrap_or(0),
                mountpoint: Some(f[4]).filter(|m| m.starts_with('/')).map(str::to_owned),
                compression: f[5].to_owned(),
                compress_ratio: f[6].trim_end_matches('x').to_owned(),
                quota: num(f[7]).filter(|q| *q > 0),
                kind: f[8].to_owned(),
            })
        })
        .collect()
}

pub const SNAPSHOT_LIST_ARGS: [&str; 8] = ["list", "-Hp", "-t", "snapshot", "-o", "name,used,referenced,creation", "-s", "creation"];

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub name: String,
    pub dataset: String,
    pub snapshot: String,
    pub used: u64,
    pub referenced: u64,
    pub created: u64,
}

pub fn parse_snapshots(text: &str) -> Vec<Snapshot> {
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() < 4 {
                return None;
            }
            let (dataset, snapshot) = f[0].split_once('@')?;
            Some(Snapshot {
                name: f[0].to_owned(),
                dataset: dataset.to_owned(),
                snapshot: snapshot.to_owned(),
                used: num(f[1]).unwrap_or(0),
                referenced: num(f[2]).unwrap_or(0),
                created: num(f[3]).unwrap_or(0),
            })
        })
        .collect()
}

/// Minimum disks for each layout Feather offers.
pub fn min_disks(layout: &str) -> Option<usize> {
    Some(match layout {
        "stripe" => 1,
        "mirror" => 2,
        "raidz1" => 3,
        "raidz2" => 4,
        "raidz3" => 5,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(valid_pool_name("tank"));
        assert!(valid_pool_name("Media_2"));
        assert!(!valid_pool_name("mirror1"));
        assert!(!valid_pool_name("c0"));
        assert!(!valid_pool_name("1pool"));
        assert!(!valid_pool_name("bad name"));
        assert!(valid_dataset_name("tank/media/movies"));
        assert!(!valid_dataset_name("tank//x"));
        assert!(!valid_dataset_name("tank/../etc"));
        assert!(valid_snapshot_name("tank/media@feather-daily-20261130"));
        assert!(!valid_snapshot_name("tank/media"));
        assert!(!valid_snapshot_name("tank@a b"));
    }

    #[test]
    fn pool_list() {
        let out = "tank\t11991548690432\t3762409463808\t8229139226624\t3\t31\tONLINE\t1.00\nfast\t998579896320\t-\t-\t-\t0\tFAULTED\t-\n";
        let pools = parse_pool_list(out);
        assert_eq!(pools.len(), 2);
        assert_eq!(pools[0].capacity, 31);
        assert_eq!(pools[0].fragmentation, Some(3));
        assert_eq!(pools[1].allocated, 0);
        assert_eq!(pools[1].health, "FAULTED");
    }

    const STATUS: &str = "  pool: tank
 state: DEGRADED
status: One or more devices could not be used because the label is missing or
\tinvalid.  Sufficient replicas exist for the pool to continue
\tfunctioning in a degraded state.
action: Replace the device using 'zpool replace'.
   see: https://openzfs.github.io/openzfs-docs/msg/ZFS-8000-4J
  scan: scrub repaired 0B in 00:10:02 with 0 errors on Sun Nov 29 00:34:03 2026
config:

\tNAME                                   STATE     READ WRITE CKSUM
\ttank                                   DEGRADED     0     0     0
\t  raidz1-0                             DEGRADED     0     0     0
\t    /dev/disk/by-id/ata-WDC-1-part1    ONLINE       0     0     0
\t    /dev/disk/by-id/ata-WDC-2-part1    ONLINE       0     0     2
\t    1234567890                         UNAVAIL      0     0     0  was /dev/sdc1
\tlogs
\t  /dev/nvme0n1p3                       ONLINE       0     0     0

errors: No known data errors

  pool: fast
 state: ONLINE
  scan: scrub in progress since Mon Nov 30 10:00:00 2026
\t120G / 500G scanned at 1.2G/s, 60G / 500G issued at 600M/s
config:

\tNAME            STATE     READ WRITE CKSUM
\tfast            ONLINE       0     0     0
\t  mirror-0      ONLINE       0     0     0
\t    /dev/sdd1   ONLINE       0     0     0
\t    /dev/sde1   ONLINE       0     0     0

errors: No known data errors
";

    #[test]
    fn pool_status() {
        let pools = parse_pool_status(STATUS);
        assert_eq!(pools.len(), 2);
        let tank = &pools[0];
        assert_eq!(tank.state, "DEGRADED");
        assert!(tank.status.as_deref().unwrap().ends_with("degraded state."));
        assert_eq!(tank.vdevs.len(), 2, "{:#?}", tank.vdevs);
        let root = &tank.vdevs[0];
        assert_eq!(root.name, "tank");
        let raidz = &root.children[0];
        assert_eq!(raidz.name, "raidz1-0");
        assert_eq!(raidz.children.len(), 3);
        assert_eq!(raidz.children[1].checksum_errors, 2);
        assert_eq!(raidz.children[2].note.as_deref(), Some("was /dev/sdc1"));
        assert_eq!(tank.vdevs[1].name, "logs");
        assert_eq!(tank.vdevs[1].children.len(), 1);
        assert!(!tank.scrubbing());

        let fast = &pools[1];
        assert!(fast.scrubbing());
        assert!(fast.scan.as_deref().unwrap().contains("scanned"));
        assert_eq!(fast.vdevs[0].children[0].children.len(), 2);
    }

    #[test]
    fn datasets_and_snapshots() {
        let ds = parse_datasets("tank\t100\t900\t50\t/DATA/tank\tzstd\t1.31x\t0\tfilesystem\ntank/vm\t10\t900\t10\t-\tlz4\t1.00x\t-\tvolume\n");
        assert_eq!(ds.len(), 2);
        assert_eq!(ds[0].mountpoint.as_deref(), Some("/DATA/tank"));
        assert_eq!(ds[0].compress_ratio, "1.31");
        assert_eq!(ds[0].quota, None);
        assert_eq!(ds[1].mountpoint, None);

        let snaps = parse_snapshots("tank/media@feather-daily-20261130-0300\t1024\t2048\t1796000000\n");
        assert_eq!(snaps[0].dataset, "tank/media");
        assert_eq!(snaps[0].snapshot, "feather-daily-20261130-0300");
        assert_eq!(snaps[0].created, 1796000000);
    }
}
