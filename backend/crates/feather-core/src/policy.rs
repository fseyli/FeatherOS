//! The command policy: which privileged invocations the agent will run.
//!
//! Every program the web service may ask the agent to run has a rule here that
//! checks the *whole* argument vector against an exact shape. Anything else is
//! refused, so a compromised web service gains only the specific actions the
//! web interface already offers — never a root shell, arbitrary files or
//! arbitrary mount points. Arguments never pass through a shell.

use crate::names::{
    valid_compression, valid_dataset_name, valid_device_path, valid_iface, valid_pool_name, valid_snapshot_name,
    valid_tunnel_name, valid_unix_user,
};

/// Where `zpool create -m` may mount new pools.
pub const POOL_MOUNT_ROOT: &str = "/DATA";
pub const SMB_CONF: &str = "/etc/samba/smb.conf";

/// Facts about the running system the policy needs (looked up by the agent).
pub trait SystemView {
    /// The numeric id of a local user, if it exists.
    fn uid_of(&self, user: &str) -> Option<u32>;
}

/// Reads `/etc/passwd`.
pub struct HostSystem;

impl SystemView for HostSystem {
    fn uid_of(&self, user: &str) -> Option<u32> {
        let text = std::fs::read_to_string("/etc/passwd").ok()?;
        text.lines().find_map(|line| {
            let mut f = line.split(':');
            (f.next()? == user).then(|| f.nth(1)?.parse().ok()).flatten()
        })
    }
}

/// Lowest uid of a regular (human) account on Debian.
pub const FIRST_REGULAR_UID: u32 = 1000;

/// Programs the web service runs itself because they need no privileges.
pub fn runs_unprivileged(program: &str, args: &[String]) -> bool {
    match program {
        "lsblk" | "id" | "ffprobe" | "ffmpeg" | "caddy" | "docker" | "ip" => true,
        "systemctl" => matches!(args.first().map(String::as_str), Some("is-active" | "is-enabled")),
        "apt" => args == ["list", "--upgradable"],
        _ => false,
    }
}

/// Check an invocation. `Err` carries a human-readable reason.
pub fn check(program: &str, args: &[String], sys: &dyn SystemView) -> Result<(), String> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    if a.iter().any(|x| x.contains('\0') || x.contains('\n')) {
        return Err("arguments may not contain control characters".into());
    }
    let ok = match program {
        "zpool" => zpool(&a),
        "zfs" => zfs(&a),
        "smartctl" => matches!(a.as_slice(), ["-j", "-a", "-n", "standby", dev] if valid_device_path(dev)),
        "lsblk" => a.iter().all(|x| x.starts_with('-') && x.len() <= 3 || is_column_list(x)),
        "systemctl" => systemctl(&a),
        "networkctl" => matches!(a.as_slice(), ["reload"]) || matches!(a.as_slice(), ["reconfigure", i] if valid_iface(i)),
        "ip" => matches!(a.as_slice(), ["-j", "route" | "addr" | "link", "show", ..]) && a.iter().skip(3).all(|x| valid_iface(x) || *x == "default"),
        "tailscale" => matches!(
            a.as_slice(),
            ["status", "--json"] | ["down"] | ["logout"] | ["up", "--accept-dns=false", "--timeout=600s"]
        ),
        "wg" => a == ["show", "interfaces"],
        "testparm" => a == ["-s", SMB_CONF],
        "smbcontrol" => a == ["smbd", "reload-config"],
        "exportfs" => a == ["-ra"],
        "pdbedit" => a == ["-L"],
        "id" => matches!(a.as_slice(), ["-u", u] if valid_unix_user(u)),
        "useradd" => {
            matches!(a.as_slice(), ["--no-create-home", "--shell", "/usr/sbin/nologin", "--user-group", u]
                if valid_unix_user(u) && sys.uid_of(u).is_none())
        }
        "smbpasswd" => match a.as_slice() {
            ["-s", "-a", u] | ["-e", u] | ["-x", u] => {
                return regular_user(u, sys);
            }
            _ => false,
        },
        "apt" => a == ["list", "--upgradable"],
        "apt-get" => matches!(
            a.as_slice(),
            ["update"]
                | ["-y", "autoremove"]
                | ["-y", "-o", "Dpkg::Options::=--force-confdef", "-o", "Dpkg::Options::=--force-confold", "full-upgrade"]
        ),
        "caddy" => a == ["version"],
        _ => return Err(format!("`{program}` is not an allowed command")),
    };
    if ok { Ok(()) } else { Err(format!("`{program} {}` is not allowed", a.join(" "))) }
}

/// SMB accounts may only be regular users, never root or system accounts.
fn regular_user(user: &str, sys: &dyn SystemView) -> Result<(), String> {
    if !valid_unix_user(user) {
        return Err("invalid user name".into());
    }
    match sys.uid_of(user) {
        Some(uid) if uid >= FIRST_REGULAR_UID && uid != 65534 => Ok(()),
        Some(_) => Err(format!("`{user}` is a system account and cannot be given SMB access")),
        None => Err(format!("user `{user}` does not exist")),
    }
}

fn is_column_list(x: &str) -> bool {
    !x.is_empty() && x.len() <= 200 && x.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ',' | '-' | ':'))
}

fn is_flag_value(x: &str) -> bool {
    is_column_list(x) && !x.starts_with('-')
}

/// Read-only `list`/`get` style arguments: known flags, column lists and names.
fn listing(rest: &[&str], flags: &[&str], valued: &[&str]) -> bool {
    let mut i = 0;
    while i < rest.len() {
        let x = rest[i];
        if valued.contains(&x) {
            if !rest.get(i + 1).is_some_and(|v| is_flag_value(v)) {
                return false;
            }
            i += 2;
            continue;
        }
        if !(flags.contains(&x) || valid_dataset_name(x)) {
            return false;
        }
        i += 1;
    }
    true
}

fn zpool(a: &[&str]) -> bool {
    match a {
        ["list", rest @ ..] => listing(rest, &["-H", "-p", "-Hp"], &["-o"]),
        ["status", "-P"] => true,
        ["status", "-P", pool] => valid_pool_name(pool),
        ["scrub", pool] | ["scrub", "-s", pool] | ["destroy", pool] | ["export", pool] => valid_pool_name(pool),
        ["import"] => true,
        ["import", "-f", "-o", "altroot=/DATA", pool] => valid_pool_name(pool),
        ["replace", pool, old_dev, new_dev] => {
            valid_pool_name(pool) && valid_device_path(old_dev) && valid_device_path(new_dev)
        }
        ["add", rest @ ..] => zpool_add(rest),
        ["create", rest @ ..] => zpool_create(rest),
        _ => false,
    }
}

/// `zpool add [-f] <pool> [layout] <devices…>`
fn zpool_add(rest: &[&str]) -> bool {
    let rest = rest.strip_prefix(&["-f"]).unwrap_or(rest);
    let Some((pool, mut devices)) = rest.split_first() else {
        return false;
    };
    if !valid_pool_name(pool) {
        return false;
    }
    if let Some(first) = devices.first()
        && matches!(*first, "mirror" | "raidz" | "raidz1" | "raidz2" | "raidz3" | "spare" | "cache" | "log")
    {
        devices = &devices[1..];
    }
    !devices.is_empty() && devices.iter().all(|d| valid_device_path(d))
}

/// `zpool create -f [-o ashift=N] [-O safe=props…] -m /DATA/<pool> <pool> [layout] <devices…>`
fn zpool_create(rest: &[&str]) -> bool {
    let mut i = 0;
    let mut mount = None;
    while i < rest.len() && rest[i].starts_with('-') {
        match rest[i] {
            "-f" => i += 1,
            "-o" => {
                let Some(v) = rest.get(i + 1) else { return false };
                let ok = v.strip_prefix("ashift=").is_some_and(|n| n.parse::<u8>().is_ok_and(|n| (9..=16).contains(&n)));
                if !ok {
                    return false;
                }
                i += 2;
            }
            "-O" => {
                let Some(v) = rest.get(i + 1) else { return false };
                if !safe_dataset_prop(v) && !matches!(*v, "xattr=sa" | "acltype=posixacl" | "atime=off" | "atime=on") {
                    return false;
                }
                i += 2;
            }
            "-m" => {
                mount = rest.get(i + 1).copied();
                i += 2;
            }
            _ => return false,
        }
    }
    let Some(pool) = rest.get(i) else { return false };
    if !valid_pool_name(pool) {
        return false;
    }
    // The mount point is mandatory and must be /DATA/<pool>.
    if mount != Some(format!("{POOL_MOUNT_ROOT}/{pool}").as_str()) {
        return false;
    }
    let mut devices = &rest[i + 1..];
    if let Some(first) = devices.first() {
        if matches!(*first, "mirror" | "raidz" | "raidz1" | "raidz2" | "raidz3") {
            devices = &devices[1..];
        }
    }
    !devices.is_empty() && devices.iter().all(|d| valid_device_path(d))
}

/// Dataset properties the web interface may set.
fn safe_dataset_prop(v: &str) -> bool {
    match v.split_once('=') {
        Some(("compression", c)) => valid_compression(c),
        Some(("quota", q)) => q == "none" || (q.parse::<u64>().is_ok()),
        _ => false,
    }
}

fn zfs(a: &[&str]) -> bool {
    match a {
        ["list", rest @ ..] => listing(rest, &["-H", "-p", "-Hp", "-r"], &["-o", "-t", "-s", "-d"]),
        ["create", rest @ ..] => {
            let Some((name, opts)) = rest.split_last() else { return false };
            let mut i = 0;
            while i < opts.len() {
                match opts[i] {
                    "-p" => i += 1,
                    "-o" if opts.get(i + 1).is_some_and(|v| safe_dataset_prop(v)) => i += 2,
                    _ => return false,
                }
            }
            valid_dataset_name(name) && name.contains('/')
        }
        ["set", prop, name] => safe_dataset_prop(prop) && valid_dataset_name(name),
        ["snapshot", snap] | ["snapshot", "-r", snap] => valid_snapshot_name(snap),
        ["rollback", snap] | ["rollback", "-r", snap] => valid_snapshot_name(snap),
        // Pool roots are destroyed with `zpool destroy`, never here.
        ["destroy", name] | ["destroy", "-r", name] => {
            valid_snapshot_name(name) || (valid_dataset_name(name) && name.contains('/'))
        }
        _ => false,
    }
}

/// Units the web interface manages.
fn managed_unit(unit: &str) -> bool {
    matches!(unit, "smbd" | "nmbd" | "nfs-server" | "systemd-networkd" | "tailscaled" | "caddy" | "docker")
        || unit.strip_prefix("wg-quick@").is_some_and(valid_tunnel_name)
}

fn systemctl(a: &[&str]) -> bool {
    match a {
        ["reboot"] | ["poweroff"] | ["daemon-reload"] => true,
        ["is-active" | "is-enabled", "--quiet", unit] | ["is-active" | "is-enabled", unit] => managed_unit(unit),
        ["enable" | "disable", "--now", unit] => managed_unit(unit),
        ["start" | "stop" | "restart" | "reload-or-restart", unit] => managed_unit(unit),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake;
    impl SystemView for Fake {
        fn uid_of(&self, user: &str) -> Option<u32> {
            match user {
                "root" => Some(0),
                "daemon" => Some(1),
                "alex" => Some(1000),
                _ => None,
            }
        }
    }

    fn v(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }
    fn allowed(p: &str, args: &[&str]) -> bool {
        check(p, &v(args), &Fake).is_ok()
    }

    #[test]
    fn unknown_programs_are_refused() {
        assert!(!allowed("bash", &["-c", "id"]));
        assert!(!allowed("rm", &["-rf", "/"]));
        assert!(!allowed("/usr/sbin/zpool", &["list"]));
    }

    #[test]
    fn zpool_create_shapes() {
        let good = [
            "create", "-f", "-o", "ashift=12", "-O", "atime=off", "-O", "xattr=sa", "-O", "acltype=posixacl",
            "-O", "compression=lz4", "-m", "/DATA/tank", "tank", "raidz1", "/dev/disk/by-id/ata-A", "/dev/disk/by-id/ata-B",
        ];
        assert!(allowed("zpool", &good));
        // mount point elsewhere
        let mut bad = good.to_vec();
        bad[14] = "/etc";
        assert!(!allowed("zpool", &bad));
        // mountpoint for a different pool
        let mut bad = good.to_vec();
        bad[14] = "/DATA/other";
        assert!(!allowed("zpool", &bad));
        // arbitrary property
        let mut bad = good.to_vec();
        bad[5] = "mountpoint=/etc";
        assert!(!allowed("zpool", &bad));
        // non-device vdev
        let mut bad = good.to_vec();
        bad[17] = "/etc/passwd";
        assert!(!allowed("zpool", &bad));
        // missing -m
        assert!(!allowed("zpool", &["create", "-f", "tank", "/dev/sdb"]));
    }

    #[test]
    fn zfs_shapes() {
        assert!(allowed("zfs", &["list", "-Hp", "-t", "snapshot", "-o", "name,used,referenced,creation", "-s", "creation", "-d", "1", "tank/media"]));
        assert!(allowed("zfs", &["create", "-p", "-o", "compression=zstd", "-o", "quota=1000", "tank/media"]));
        assert!(!allowed("zfs", &["create", "-o", "mountpoint=/etc", "tank/x"]));
        assert!(!allowed("zfs", &["create", "tank"]));
        assert!(allowed("zfs", &["set", "quota=none", "tank/media"]));
        assert!(!allowed("zfs", &["set", "mountpoint=/root", "tank/media"]));
        assert!(!allowed("zfs", &["set", "sharenfs=on", "tank/media"]));
        assert!(allowed("zfs", &["destroy", "-r", "tank/media"]));
        assert!(allowed("zfs", &["destroy", "tank/media@s1"]));
        assert!(!allowed("zfs", &["destroy", "-r", "tank"]));
        assert!(allowed("zfs", &["rollback", "-r", "tank/media@s1"]));
        assert!(!allowed("zfs", &["list", "-o", "name", "--", "x"]));
    }

    #[test]
    fn services_and_power() {
        assert!(allowed("systemctl", &["reboot"]));
        assert!(allowed("systemctl", &["enable", "--now", "wg-quick@home"]));
        assert!(!allowed("systemctl", &["enable", "--now", "ssh"]));
        assert!(!allowed("systemctl", &["stop", "featheros"]));
        assert!(!allowed("systemctl", &["edit", "smbd"]));
        assert!(allowed("networkctl", &["reconfigure", "enp1s0"]));
        assert!(!allowed("networkctl", &["reconfigure", "../x"]));
    }

    #[test]
    fn accounts() {
        assert!(allowed("useradd", &["--no-create-home", "--shell", "/usr/sbin/nologin", "--user-group", "sam"]));
        assert!(!allowed("useradd", &["--no-create-home", "--shell", "/bin/bash", "--user-group", "sam"]));
        assert!(!allowed("useradd", &["--no-create-home", "--shell", "/usr/sbin/nologin", "--user-group", "alex"]));
        assert!(allowed("smbpasswd", &["-s", "-a", "alex"]));
        assert!(!allowed("smbpasswd", &["-s", "-a", "root"]));
        assert!(!allowed("smbpasswd", &["-s", "-a", "daemon"]));
        assert!(!allowed("smbpasswd", &["-s", "-a", "ghost"]));
    }

    #[test]
    fn devices_for_smart() {
        assert!(allowed("smartctl", &["-j", "-a", "-n", "standby", "/dev/nvme0n1"]));
        assert!(!allowed("smartctl", &["-j", "-a", "-n", "standby", "/dev/sda", "--log=x"]));
        assert!(!allowed("smartctl", &["-s", "on", "/dev/sda"]));
    }

    #[test]
    fn updates() {
        assert!(allowed("apt-get", &["update"]));
        assert!(!allowed("apt-get", &["install", "-y", "netcat"]));
        assert!(!allowed("apt-get", &["-y", "-o", "APT::Update::Pre-Invoke::=sh", "update"]));
    }
}
