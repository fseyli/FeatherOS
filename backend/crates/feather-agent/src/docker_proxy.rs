//! Agent-side Docker HTTP proxy (M7).
//!
//! Removes the need for the unprivileged `feather-daemon` account to sit in the
//! root-equivalent `docker` group. `feather-agent` listens on
//! `/run/feather/docker-proxy.sock` (mode `0660`, group `feather`, SO_PEERCRED
//! checked to `root` + `feather` only), inspects the HTTP request line, blocks
//! high-risk Docker control endpoints (`/swarm`, `/plugins`, `/secrets`,
//! `/configs`, `/nodes`, `/services`), and forwards approved container/image/
//! volume/network/version requests to `/var/run/docker.sock`.

use std::{os::unix::fs::PermissionsExt, path::{Path, PathBuf}};

use feather_core::docker_policy::{allow_docker_request, inspect_container_create_body};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
};

pub const DEFAULT_DOCKER_PROXY_SOCKET: &str = "/run/feather/docker-proxy.sock";
const UPSTREAM_DOCKER_SOCKET: &str = "/var/run/docker.sock";

/// Spawn the Docker proxy listener alongside the main agent socket.
pub fn spawn(proxy_socket: PathBuf, allowed_uids: Vec<u32>, group_gid: Option<u32>) {
    tokio::spawn(async move {
        if let Err(err) = serve(&proxy_socket, &allowed_uids, group_gid).await {
            tracing::warn!(error = %err, socket = %proxy_socket.display(), "docker proxy stopped");
        }
    });
}

async fn serve(proxy_socket: &Path, allowed_uids: &[u32], group_gid: Option<u32>) -> anyhow::Result<()> {
    if let Some(parent) = proxy_socket.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if proxy_socket.exists() {
        let _ = std::fs::remove_file(proxy_socket);
    }
    let listener = UnixListener::bind(proxy_socket)?;
    std::fs::set_permissions(proxy_socket, std::fs::Permissions::from_mode(0o660))?;
    if let Some(gid) = group_gid {
        let _ = std::os::unix::fs::chown(proxy_socket, None, Some(gid));
    }
    tracing::info!(socket = %proxy_socket.display(), "Feather Docker proxy listening");

    loop {
        let (mut client, _) = listener.accept().await?;
        let cred = match client.peer_cred() {
            Ok(c) => c,
            Err(_) => continue,
        };
        if !allowed_uids.contains(&cred.uid()) {
            tracing::warn!(uid = cred.uid(), "rejected unauthorized peer on Docker proxy socket");
            continue;
        }
        tokio::spawn(async move {
            let _ = handle_conn(&mut client).await;
        });
    }
}

async fn handle_conn(client: &mut UnixStream) -> std::io::Result<()> {
    let mut buf = vec![0u8; 8192];
    let n = client.read(&mut buf).await?;
    if n == 0 {
        return Ok(());
    }
    let head = String::from_utf8_lossy(&buf[..n]);
    let first_line = head.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");

    if let Err(reason) = allow_docker_request(method, path) {
        let body = format!("{{\"message\":\"{reason}\"}}");
        let resp = format!(
            "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        client.write_all(resp.as_bytes()).await?;
        return Ok(());
    }

    if method == "POST"
        && path.contains("/containers/create")
        && let Some(pos) = buf[..n].windows(4).position(|w| w == b"\r\n\r\n")
        && let Err(reason) = inspect_container_create_body(&buf[pos + 4..n])
    {
        let body = format!("{{\"message\":\"{reason}\"}}");
        let resp = format!(
            "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        client.write_all(resp.as_bytes()).await?;
        return Ok(());
    }

    let mut upstream = match UnixStream::connect(UPSTREAM_DOCKER_SOCKET).await {
        Ok(s) => s,
        Err(err) => {
            let body = format!("{{\"message\":\"Docker daemon unreachable: {err}\"}}");
            let resp = format!(
                "HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            client.write_all(resp.as_bytes()).await?;
            return Ok(());
        }
    };

    upstream.write_all(&buf[..n]).await?;
    let _ = tokio::io::copy_bidirectional(client, &mut upstream).await;
    Ok(())
}
