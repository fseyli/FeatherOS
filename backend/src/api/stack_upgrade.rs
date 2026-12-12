//! Health-gated Compose updates. Only the stopped data copy runs as the agent.
use super::{AppState, Command, Duration, RunEvent, StackLocation, mpsc, run_step};
use feather_core::{durable, protocol::Op};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io, path::PathBuf};
use tokio::fs;

#[derive(Serialize, Deserialize)]
struct Revision {
    compose: String,
    env: Option<String>,
}

async fn revision(loc: &StackLocation) -> io::Result<Revision> {
    let env = match fs::read_to_string(loc.dir.join(".env")).await {
        Ok(text) => Some(text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    Ok(Revision {
        compose: fs::read_to_string(&loc.file).await?,
        env,
    })
}

fn directory(state: &AppState, loc: &StackLocation) -> PathBuf {
    state.cfg.data_dir.join("upgrade").join(&loc.name)
}

pub(super) async fn remember(state: &AppState, loc: &StackLocation) -> io::Result<()> {
    let dir = directory(state, loc);
    fs::create_dir_all(&dir).await?;
    durable::replace(
        &dir.join("deployed.json"),
        &serde_json::to_vec(&revision(loc).await?)?,
    )
    .await
}

/// Capture a pre-v0.4 installation before its first edit. Further edits
/// must not overwrite the last deployed revision.
pub(super) async fn before_edit(state: &AppState, loc: &StackLocation) -> io::Result<()> {
    if loc.file.try_exists()? && !directory(state, loc).join("deployed.json").try_exists()? {
        remember(state, loc).await?;
    }
    Ok(())
}

async fn checkpoint(
    loc: &StackLocation,
    restore: bool,
) -> anyhow::Result<BTreeMap<String, String>> {
    let value = crate::sys::agent()?
        .action(Op::AppCheckpoint {
            stack: loc.name.clone(),
            restore,
        })
        .await?;
    Ok(serde_json::from_value(value)?)
}

async fn compose(
    state: &AppState,
    loc: &StackLocation,
    tx: &mpsc::Sender<RunEvent>,
    args: &[&str],
) -> anyhow::Result<()> {
    let code = tokio::time::timeout(Duration::from_secs(360), run_step(state, loc, args, tx))
        .await?
        .map_err(anyhow::Error::msg)?;
    anyhow::ensure!(code == 0, "Compose exited with code {code}");
    Ok(())
}

async fn pinned(state: &AppState, loc: &StackLocation) -> anyhow::Result<PathBuf> {
    let images = checkpoint(loc, false).await?;
    let mut services = BTreeMap::new();
    for (service, id) in &images {
        let tag = format!("feather-rollback/{}:prior-{service}", loc.name);
        let result = Command::new("docker")
            .args(["image", "tag", id, &tag])
            .kill_on_drop(true)
            .status()
            .await?;
        anyhow::ensure!(result.success(), "could not preserve the previous image");
        services.insert(
            service,
            serde_json::json!({"image":tag,"pull_policy":"never"}),
        );
    }
    let path = directory(state, loc).join("images.json");
    durable::replace(
        &path,
        &serde_json::to_vec(&serde_json::json!({"services":services}))?,
    )
    .await?;
    Ok(path)
}

async fn update(
    state: &AppState,
    loc: &StackLocation,
    tx: &mpsc::Sender<RunEvent>,
) -> anyhow::Result<()> {
    let dir = directory(state, loc);
    fs::create_dir_all(&dir).await?;
    let current = dir.join("deployed.json");
    before_edit(state, loc).await?;
    let raw = fs::read(current).await?;
    let previous: Revision = serde_json::from_slice(&raw)?;
    durable::replace(&dir.join("previous.json"), &raw).await?;
    let wait = [
        "up",
        "-d",
        "--wait",
        "--wait-timeout",
        "120",
        "--remove-orphans",
        "--pull",
        "never",
    ];
    let existing = super::docker::list_containers(state.docker()?).await?;
    if !existing
        .iter()
        .any(|c| c.project.as_ref() == Some(&loc.name))
    {
        compose(state, loc, tx, &wait).await?;
        remember(state, loc).await?;
        return Ok(());
    }
    compose(state, loc, tx, &["stop"]).await?;
    let pins = match pinned(state, loc).await {
        Ok(path) => path,
        Err(err) => {
            // No migration was attempted. Restart the original containers.
            compose(state, loc, tx, &["start"]).await?;
            return Err(err);
        }
    };
    match compose(state, loc, tx, &wait).await {
        Ok(()) => remember(state, loc).await?,
        Err(cause) => {
            // Never let the old image open the migrated database.
            compose(state, loc, tx, &["stop"]).await?;
            let images = checkpoint(loc, true).await?;
            durable::replace(&loc.file, previous.compose.as_bytes()).await?;
            let env = loc.dir.join(".env");
            if let Some(text) = previous.env {
                durable::replace(&env, text.as_bytes()).await?;
            } else if env.try_exists()? {
                fs::remove_file(env).await?;
                durable::sync_dir(&loc.dir).await?;
            }
            let mut rollback = vec![
                "-f",
                pins.to_str()
                    .ok_or_else(|| anyhow::anyhow!("invalid checkpoint path"))?,
            ];
            rollback.extend(wait);
            compose(state, loc, tx, &rollback).await?;
            let docker = state.docker()?;
            let containers = super::docker::list_containers(docker).await?;
            for (name, digest) in images {
                let c = containers
                    .iter()
                    .find(|c| {
                        c.project.as_ref() == Some(&loc.name) && c.service.as_ref() == Some(&name)
                    })
                    .ok_or_else(|| anyhow::anyhow!("missing restored service"))?;
                let actual = docker.inspect_container(&c.id, None).await?;
                anyhow::ensure!(
                    actual.image.as_ref() == Some(&digest),
                    "restored image mismatch"
                );
            }
            anyhow::bail!("{cause}. Previous images, configuration and data restored")
        }
    }
    Ok(())
}

pub(super) async fn deploy(
    state: &AppState,
    loc: &StackLocation,
    tx: &mpsc::Sender<RunEvent>,
) -> Result<i32, String> {
    update(state, loc, tx)
        .await
        .map(|()| 0)
        .map_err(|e| e.to_string())
}
