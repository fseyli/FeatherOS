//! Match each dependency against the agent's boot-time identity check.
//! A missing child mount also invalidates backups of its parent.
use std::{collections::BTreeMap, io, path::Path};

type Registry = BTreeMap<String, Option<[String; 3]>>;
const STATUS: &str = "/run/feather/volumes.json";

fn matches(path: &Path, recursive: bool, registry: &Registry, mounts: &str) -> bool {
    registry.iter().all(|(root, expected)| {
        if !path.starts_with(root) && !(recursive && Path::new(root).starts_with(path)) {
            return true;
        }
        let Some([device, sub, fs]) = expected else {
            return false;
        };
        mounts
            .lines()
            .rev()
            .find_map(|line| {
                let (pre, post) = line.split_once(" - ")?;
                let mut fields = pre.split_whitespace().skip(2);
                let (dev, base, at) = (fields.next()?, fields.next()?, fields.next()?);
                (at.replace("\\040", " ").replace("\\134", "\\") == *root).then(|| {
                    dev == device && base == sub && post.split_whitespace().next() == Some(fs)
                })
            })
            .unwrap_or(false)
    })
}

pub fn require(path: &Path, recursive: bool) -> io::Result<()> {
    if !cfg!(target_os = "linux") || !path.starts_with("/DATA") {
        return Ok(());
    }
    let content = match std::fs::read(STATUS) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    let registry: Registry = serde_json::from_slice(&content)?;
    if registry.is_empty() {
        return Ok(());
    }
    let mounts = std::fs::read_to_string("/proc/self/mountinfo")?;
    if !matches(path, recursive, &registry, &mounts) {
        return Err(io::Error::other(format!(
            "data mount unavailable for {}",
            path.display()
        )));
    }
    Ok(())
}

pub async fn refresh(boot: bool) -> io::Result<()> {
    let status = tokio::process::Command::new("/usr/bin/python3")
        .args([
            "-I",
            "-c",
            include_str!("volumes.py"),
            "/var/lib/feather-agent",
            STATUS,
            if boot { "boot" } else { "refresh" },
        ])
        .kill_on_drop(true)
        .status()
        .await?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other("storage inventory failed"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lost_replaced_and_unrelated_mounts() {
        let table = "20 0 8:3 / /DATA/Family\\040Disk rw - ext4 /dev/sda3 rw";
        let root = "/DATA/Family Disk";
        let path = Path::new("/DATA/Family Disk/photos");
        let mut reg = Registry::new();
        reg.insert(root.into(), Some(["8:3".into(), "/".into(), "ext4".into()]));
        assert!(matches(path, true, &reg, table));
        assert!(!matches(path, false, &reg, &table.replace("8:3", "8:4")));
        assert!(!matches(Path::new("/DATA"), true, &reg, ""));
        let stacked = format!("{table}\n{}", table.replace("8:3", "8:4"));
        assert!(!matches(path, false, &reg, &stacked));
        reg.insert(root.into(), None);
        assert!(!matches(path, false, &reg, table));
        assert!(matches(Path::new("/DATA/Family Disk 2"), true, &reg, table));
    }
}
