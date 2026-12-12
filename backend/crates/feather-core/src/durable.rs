//! Durability boundaries shared by the daemon and agent.
use std::{
    io,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};
use tokio::io::AsyncWriteExt;

pub const RESERVE: u64 = 256 << 20;

#[cfg(unix)]
pub fn available(path: &Path) -> io::Result<u64> {
    use std::{ffi::CString, mem::MaybeUninit, os::unix::ffi::OsStrExt};
    let path = path
        .ancestors()
        .find(|p| p.exists())
        .ok_or(io::ErrorKind::NotFound)?;
    let path = CString::new(path.as_os_str().as_bytes())?;
    let mut buf = MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: path is NUL-terminated and buf is read only when statvfs succeeds.
    let fs = unsafe {
        if libc::statvfs(path.as_ptr(), buf.as_mut_ptr()) != 0 {
            return Err(io::Error::last_os_error());
        }
        buf.assume_init()
    };
    Ok((u128::from(fs.f_bavail) * u128::from(fs.f_frsize)).min(u128::from(u64::MAX)) as u64)
}

#[cfg(not(unix))]
pub fn available(_: &Path) -> io::Result<u64> {
    Ok(u64::MAX)
}

pub fn reserve(path: &Path, bytes: u64) -> io::Result<()> {
    if available(path)? < RESERVE.saturating_add(bytes) {
        return Err(io::Error::other(
            "insufficient space after reserving system headroom",
        ));
    }
    Ok(())
}

pub async fn sync_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    tokio::fs::File::open(path).await?.sync_all().await?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Acknowledge replacement only after both content and directory are durable.
pub async fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut options = tokio::fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    options.mode(0o600);
    let (tmp, mut file) = loop {
        let name = format!(
            ".feather-{}-{}.tmp",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let tmp = dir.join(name);
        match options.open(&tmp).await {
            Ok(file) => break (tmp, file),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    let result = async {
        file.write_all(bytes).await?;
        file.flush().await?;
        file.sync_all().await?;
        drop(file);
        tokio::fs::rename(&tmp, path).await?;
        sync_dir(dir).await
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(tmp).await;
    }
    result
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn replace_leaves_no_partial_files() {
        let dir = std::env::temp_dir().join(format!("feather-durable-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let target = dir.join("state");
        for data in [b"old", b"new"] {
            super::replace(&target, data).await.unwrap();
            assert_eq!(std::fs::read(&target).unwrap(), data);
        }
        assert_eq!(dir.read_dir().unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
