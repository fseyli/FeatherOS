//! Running host tools.
//!
//! Programs that need no privileges (`lsblk`, `ffprobe`, …) run directly in
//! this process. Everything else goes to the Feather agent, which checks the
//! exact argument vector against `feather_core::policy` before running it as
//! root. Arguments never pass through a shell.

use std::{ffi::OsStr, process::Stdio, sync::OnceLock, time::Duration};

use feather_core::{client::AgentClient, policy};
use tokio::{io::AsyncWriteExt, process::Command};

use crate::error::{ApiResult, AppError};

pub use feather_core::exec::Output;

static AGENT: OnceLock<AgentClient> = OnceLock::new();

/// Install the agent client. Called once at start-up.
pub fn init(client: AgentClient) {
    let _ = AGENT.set(client);
}

/// The agent client for typed operations.
pub fn agent() -> ApiResult<&'static AgentClient> {
    AGENT.get().ok_or_else(|| AppError::Unavailable("the Feather agent is not configured".into()))
}

/// Run a program and capture its output. A missing program becomes a 503
/// naming the Debian package to install; a refused one becomes a 403.
pub async fn run<I, S>(program: &str, args: I, input: Option<&str>, timeout: Duration) -> ApiResult<Output>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let os_args: Vec<std::ffi::OsString> = args.into_iter().map(|a| a.as_ref().to_owned()).collect();
    let text_args: Option<Vec<String>> = os_args.iter().map(|a| a.to_str().map(str::to_owned)).collect();
    // Unprivileged tools run here (they are the only ones taking non-UTF-8 paths).
    if policy::runs_unprivileged(program, text_args.as_deref().unwrap_or(&[])) {
        return run_local(program, &os_args, input, timeout).await;
    }
    let args = text_args.ok_or_else(|| AppError::BadRequest(format!("{program}: arguments must be valid text")))?;
    Ok(agent()?.run(program, &args, input, timeout).await?)
}

async fn run_local(program: &str, args: &[std::ffi::OsString], input: Option<&str>, timeout: Duration) -> ApiResult<Output> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .env("LC_ALL", "C")
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => AppError::Unavailable(format!(
            "`{program}` is not installed on this server{}",
            feather_core::exec::package_hint(program)
        )),
        _ => AppError::Internal(anyhow::anyhow!("cannot run {program}: {err}")),
    })?;
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        stdin.write_all(text.as_bytes()).await?;
        drop(stdin);
    }
    let output = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| AppError::Internal(anyhow::anyhow!("{program} timed out")))??;
    Ok(Output {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        code: output.status.code().unwrap_or(-1),
    })
}

/// Like [`run`], but a non-zero exit becomes a 400 carrying the tool's message.
pub async fn run_ok<I, S>(program: &str, args: I, timeout: Duration) -> ApiResult<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let out = run(program, args, None, timeout).await?;
    if out.success() {
        Ok(out.stdout)
    } else {
        Err(AppError::BadRequest(format!("{program}: {}", out.error_text())))
    }
}

pub const SHORT: Duration = Duration::from_secs(15);
pub const LONG: Duration = Duration::from_secs(120);
