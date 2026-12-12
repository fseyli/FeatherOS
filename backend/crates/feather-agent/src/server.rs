use std::{os::unix::fs::PermissionsExt, path::PathBuf, sync::Arc};

use anyhow::Context as _;
use feather_core::{
    CoreError, PROTOCOL_VERSION,
    ops::{self, Context},
    protocol::{Event, Op, Request, TermIn},
    pty, wire,
};
use serde::Deserialize;
use tokio::{
    io::BufReader,
    net::{UnixListener, UnixStream},
    sync::{Semaphore, mpsc},
};

pub struct Options {
    socket: PathBuf,
    config: PathBuf,
    group: String,
    state_dir: PathBuf,
}

impl Options {
    pub fn from_args() -> anyhow::Result<Self> {
        let mut opts = Options {
            socket: PathBuf::from(feather_core::DEFAULT_SOCKET),
            config: PathBuf::from("/etc/featheros/config.toml"),
            group: "feather".into(),
            state_dir: PathBuf::from("/var/lib/feather-agent"),
        };
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            let mut value = || args.next().with_context(|| format!("{arg} needs a value"));
            match arg.as_str() {
                "--socket" => opts.socket = value()?.into(),
                "--config" => opts.config = value()?.into(),
                "--group" => opts.group = value()?,
                "--state-dir" => opts.state_dir = value()?.into(),
                other => anyhow::bail!("unknown argument {other}"),
            }
        }
        Ok(opts)
    }
}

/// The part of the shared config file the agent reads.
#[derive(Deserialize, Default)]
struct SharedConfig {
    files_root: Option<PathBuf>,
}

/// Look up a field of `/etc/passwd` or `/etc/group` by name.
fn lookup_id(file: &str, name: &str) -> Option<u32> {
    let text = std::fs::read_to_string(file).ok()?;
    text.lines().find_map(|line| {
        let mut f = line.split(':');
        (f.next()? == name).then(|| f.nth(1)?.parse().ok()).flatten()
    })
}

struct Peers {
    uid: Option<u32>,
    gid: Option<u32>,
}

impl Peers {
    fn allowed(&self, uid: u32, gid: u32) -> bool {
        uid == 0 || Some(uid) == self.uid || Some(gid) == self.gid
    }
}

pub async fn run(opts: Options) -> anyhow::Result<()> {
    let shared: SharedConfig = match std::fs::read_to_string(&opts.config) {
        Ok(text) => toml::from_str(&text).with_context(|| format!("invalid {}", opts.config.display()))?,
        Err(_) => SharedConfig::default(),
    };
    let share_root = shared.files_root.unwrap_or_else(|| PathBuf::from("/DATA"));
    std::fs::create_dir_all(&opts.state_dir)?;
    std::fs::set_permissions(&opts.state_dir, std::fs::Permissions::from_mode(0o700))?;
    if opts.state_dir == std::path::Path::new("/var/lib/feather-agent") {
        std::fs::create_dir_all("/run/feather")?;
        feather_core::volumes::refresh(false).await?;
        tokio::spawn(async {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                if let Err(err) = feather_core::volumes::refresh(false).await {
                    tracing::warn!(%err,"volume check failed");
                }
            }
        });
    }
    let ctx = Context::host(share_root, opts.state_dir.clone());

    let peers = Arc::new(Peers { uid: lookup_id("/etc/passwd", &opts.group), gid: lookup_id("/etc/group", &opts.group) });
    if peers.gid.is_none() {
        tracing::warn!(group = %opts.group, "group not found; only root can use the agent");
    }

    if let Some(dir) = opts.socket.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let _ = std::fs::remove_file(&opts.socket);
    let listener = UnixListener::bind(&opts.socket).with_context(|| format!("cannot listen on {}", opts.socket.display()))?;
    std::fs::set_permissions(&opts.socket, std::fs::Permissions::from_mode(0o660))?;
    if let Some(gid) = peers.gid {
        std::os::unix::fs::chown(&opts.socket, Some(0), Some(gid))?;
    }

    // Start the policy-enforcing Docker socket proxy so `feather-daemon` does not need `docker` group membership.
    let mut allowed_uids = vec![0u32];
    if let Some(uid) = peers.uid {
        allowed_uids.push(uid);
    }
    let docker_proxy_sock = opts
        .socket
        .parent()
        .map(|p| p.join("docker-proxy.sock"))
        .unwrap_or_else(|| PathBuf::from(crate::docker_proxy::DEFAULT_DOCKER_PROXY_SOCKET));
    crate::docker_proxy::spawn(docker_proxy_sock, allowed_uids, peers.gid);
    tracing::info!(socket = %opts.socket.display(), "feather-agent ready");

    let slots = Arc::new(Semaphore::new(32));
    loop {
        let (stream, _) = listener.accept().await?;
        let (ctx, peers, slots) = (ctx.clone(), peers.clone(), slots.clone());
        tokio::spawn(async move {
            let Ok(_permit) = slots.acquire_owned().await else { return };
            if let Err(err) = serve(stream, ctx, &peers).await {
                tracing::debug!(error = %err, "connection ended with an error");
            }
        });
    }
}

async fn serve(stream: UnixStream, ctx: Arc<Context>, peers: &Peers) -> anyhow::Result<()> {
    let cred = stream.peer_cred()?;
    let (uid, gid) = (cred.uid(), cred.gid());
    let (read_half, mut write_half) = stream.into_split();
    if !peers.allowed(uid, gid) {
        tracing::warn!(uid, gid, "refused connection from an unauthorised process");
        let error = CoreError::forbidden("this process may not use the Feather agent");
        wire::write(&mut write_half, &Event::Error { error }).await?;
        return Ok(());
    }
    let mut reader = BufReader::new(read_half);
    let request: Request = match wire::read(&mut reader).await {
        Ok(Some(r)) => r,
        Ok(None) => return Ok(()),
        Err(error) => {
            wire::write(&mut write_half, &Event::Error { error }).await?;
            return Ok(());
        }
    };
    if request.version != PROTOCOL_VERSION {
        let error = CoreError::bad(format!("protocol {} is not supported (agent speaks {PROTOCOL_VERSION})", request.version));
        wire::write(&mut write_half, &Event::Error { error }).await?;
        return Ok(());
    }
    tracing::info!(uid, op = %request.op.name(), "operation");

    let (tx, mut rx) = mpsc::channel::<Event>(256);
    match request.op {
        Op::Terminal { cols, rows } => {
            let (in_tx, in_rx) = mpsc::channel::<TermIn>(64);
            tokio::spawn(async move {
                while let Ok(Some(msg)) = wire::read::<_, TermIn>(&mut reader).await {
                    if in_tx.send(msg).await.is_err() {
                        break;
                    }
                }
            });
            let out = tx.clone();
            tokio::spawn(async move {
                if let Err(error) = pty::session(pty::host_shell(), cols, rows, in_rx, out.clone()).await {
                    let _ = out.send(Event::Error { error }).await;
                }
            });
            drop(tx);
        }
        op => {
            tokio::spawn(ops::execute(op, ctx, tx));
        }
    }
    while let Some(ev) = rx.recv().await {
        let last = ev.is_final();
        if wire::write(&mut write_half, &ev).await.is_err() || last {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Peers;

    #[test]
    fn only_root_and_configured_service_peers_are_allowed() {
        let peers = Peers { uid: Some(421), gid: Some(422) };
        assert!(peers.allowed(0, 100));
        assert!(peers.allowed(421, 100));
        assert!(peers.allowed(501, 422));
        assert!(!peers.allowed(501, 100));
        let missing = Peers { uid: None, gid: None };
        assert!(!missing.allowed(501, 0));
        assert!(missing.allowed(0, 0));
    }
}
