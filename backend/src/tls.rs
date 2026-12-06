//! TLS material for the HTTPS listener (port 8443 by default).

use std::path::PathBuf;

use anyhow::Context;
use axum_server::tls_rustls::RustlsConfig;

use crate::config::Config;

/// Use the configured certificate, or a self-signed one generated on first
/// start and kept in `<data_dir>/tls/`.
pub async fn load_or_generate(cfg: &Config) -> anyhow::Result<RustlsConfig> {
    let (cert, key) = match (&cfg.tls.cert_path, &cfg.tls.key_path) {
        (Some(cert), Some(key)) => (cert.clone(), key.clone()),
        _ => ensure_self_signed(cfg)?,
    };
    RustlsConfig::from_pem_file(&cert, &key)
        .await
        .with_context(|| format!("cannot load TLS certificate {}", cert.display()))
}

fn ensure_self_signed(cfg: &Config) -> anyhow::Result<(PathBuf, PathBuf)> {
    let dir = cfg.data_dir.join("tls");
    let cert_path = dir.join("cert.pem");
    let key_path = dir.join("key.pem");
    if cert_path.exists() && key_path.exists() {
        return Ok((cert_path, key_path));
    }

    std::fs::create_dir_all(&dir)?;
    let hostname = sysinfo::System::host_name().unwrap_or_else(|| "feather".into());
    let names = vec![
        hostname.clone(),
        format!("{hostname}.local"),
        "localhost".to_owned(),
    ];
    let certified = rcgen::generate_simple_self_signed(names)
        .context("failed to generate self-signed certificate")?;

    std::fs::write(&cert_path, certified.cert.pem())?;
    write_private(&key_path, certified.key_pair.serialize_pem().as_bytes())?;
    tracing::info!(path = %cert_path.display(), "generated self-signed TLS certificate");
    Ok((cert_path, key_path))
}

fn write_private(path: &std::path::Path, bytes: &[u8]) -> anyhow::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}
