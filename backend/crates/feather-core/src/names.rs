//! Validators for every name that reaches a privileged command or path.

const RESERVED_POOL_NAMES: [&str; 8] = ["mirror", "raidz", "spare", "log", "cache", "draid", "special", "dedup"];

fn zfs_component_ok(part: &str) -> bool {
    !part.is_empty()
        && part != "."
        && part != ".."
        && part.len() <= 128
        && part.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
}

/// A ZFS pool name.
pub fn valid_pool_name(name: &str) -> bool {
    name.len() <= 63
        && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && zfs_component_ok(name)
        && !RESERVED_POOL_NAMES.iter().any(|r| name.starts_with(r))
        && !(name.len() > 1 && name.starts_with('c') && name[1..2].chars().all(|c| c.is_ascii_digit()))
}

/// `pool/child/grandchild`.
pub fn valid_dataset_name(name: &str) -> bool {
    let mut parts = name.split('/');
    parts.next().is_some_and(valid_pool_name) && parts.all(zfs_component_ok) && name.len() <= 255
}

/// `pool/dataset@snapshot`.
pub fn valid_snapshot_name(name: &str) -> bool {
    match name.split_once('@') {
        Some((dataset, snap)) => valid_dataset_name(dataset) && zfs_component_ok(snap),
        None => false,
    }
}

/// A network interface name.
pub fn valid_iface(name: &str) -> bool {
    (1..=15).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// A WireGuard tunnel (wg-quick) name.
pub fn valid_tunnel_name(name: &str) -> bool {
    (1..=15).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '=' | '+' | '.' | '-'))
}

/// A Linux user name as created by Feather (lowercase, no leading digit).
pub fn valid_unix_user(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// A block device path such as `/dev/sda` or `/dev/disk/by-id/ata-…`.
pub fn valid_device_path(path: &str) -> bool {
    path.starts_with("/dev/")
        && path.len() <= 255
        && !path.split('/').any(|p| p == "..")
        && path[5..].chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '.' | ':' | '+'))
}

/// Compression algorithms Feather offers for datasets.
pub fn valid_compression(value: &str) -> bool {
    matches!(value, "off" | "on" | "lz4" | "zstd" | "zstd-fast" | "gzip" | "zle")
        || value.strip_prefix("zstd-").is_some_and(|l| l.parse::<u8>().is_ok_and(|n| (1..=19).contains(&n)))
        || value.strip_prefix("gzip-").is_some_and(|l| l.parse::<u8>().is_ok_and(|n| (1..=9).contains(&n)))
}

/// RFC 1123 hostname label for Feather OS (`feather`, `home-nas-1`).
pub fn valid_hostname(name: &str) -> bool {
    (1..=63).contains(&name.len())
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zfs_names() {
        assert!(valid_pool_name("tank"));
        assert!(!valid_pool_name("mirror1"));
        assert!(!valid_pool_name("c0"));
        assert!(!valid_pool_name("1tank"));
        assert!(valid_dataset_name("tank/media/movies"));
        assert!(!valid_dataset_name("tank/../etc"));
        assert!(!valid_dataset_name("tank//x"));
        assert!(valid_snapshot_name("tank/media@daily-1"));
        assert!(!valid_snapshot_name("tank/media"));
    }

    #[test]
    fn devices() {
        assert!(valid_device_path("/dev/sda"));
        assert!(valid_device_path("/dev/disk/by-id/ata-WDC_WD40EFPX-68C6CN0_WD-WX12"));
        assert!(!valid_device_path("/dev/../etc/shadow"));
        assert!(!valid_device_path("/etc/passwd"));
        assert!(!valid_device_path("/dev/sda;rm"));
    }

    #[test]
    fn others() {
        assert!(valid_unix_user("alex"));
        assert!(!valid_unix_user("Alex"));
        assert!(!valid_unix_user("-x"));
        assert!(valid_iface("enp1s0"));
        assert!(!valid_iface("../x/y"));
        assert!(valid_compression("zstd-3"));
        assert!(!valid_compression("zstd-30"));
        assert!(!valid_compression("lz4;x"));
    }
}
