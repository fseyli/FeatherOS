//! Running programs without a shell.

use std::{process::Stdio, time::Duration};

use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::mpsc,
};

use crate::{CoreError, protocol::Event};

#[derive(Debug, Clone)]
pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub code: i32,
}

impl Output {
    pub fn success(&self) -> bool {
        self.code == 0
    }

    /// The most useful line of an error message.
    pub fn error_text(&self) -> String {
        let text = if self.stderr.trim().is_empty() { &self.stdout } else { &self.stderr };
        text.trim().lines().filter(|l| !l.trim().is_empty()).take(4).collect::<Vec<_>>().join(" ")
    }
}

pub fn package_hint(program: &str) -> &'static str {
    match program {
        "zpool" | "zfs" => " (install zfsutils-linux)",
        "smartctl" => " (install smartmontools)",
        "smbpasswd" | "pdbedit" | "smbcontrol" | "testparm" => " (install samba)",
        "exportfs" => " (install nfs-kernel-server)",
        "ffmpeg" | "ffprobe" => " (install ffmpeg)",
        "lsblk" => " (install util-linux)",
        "tailscale" => " (install tailscale)",
        "wg" => " (install wireguard-tools)",
        _ => "",
    }
}

fn command(program: &str, args: &[String]) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(args).env("LC_ALL", "C");
    if program == "apt-get" {
        cmd.env("DEBIAN_FRONTEND", "noninteractive");
    }
    cmd
}

fn spawn_error(program: &str, err: std::io::Error) -> CoreError {
    match err.kind() {
        std::io::ErrorKind::NotFound => {
            CoreError::unavailable(format!("`{program}` is not installed on this server{}", package_hint(program)))
        }
        _ => CoreError::internal(format!("cannot run {program}: {err}")),
    }
}

/// Run a program and capture its output.
pub async fn run(program: &str, args: &[String], input: Option<&str>, timeout: Duration) -> Result<Output, CoreError> {
    let mut cmd = command(program, args);
    cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| spawn_error(program, e))?;
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        stdin.write_all(text.as_bytes()).await?;
        drop(stdin);
    }
    let output = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| CoreError::internal(format!("{program} timed out")))??;
    Ok(Output {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        code: output.status.code().unwrap_or(-1),
    })
}

/// Run a program, sending each output line as an [`Event::Line`]. Returns the
/// exit code. The process keeps running if the receiver goes away.
pub async fn stream(program: &str, args: &[String], tx: &mpsc::Sender<Event>) -> Result<i32, CoreError> {
    let mut cmd = command(program, args);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(false);
    let mut child = cmd.spawn().map_err(|e| spawn_error(program, e))?;
    let pipe = |reader: Option<Box<dyn tokio::io::AsyncRead + Unpin + Send>>, stream: &'static str| {
        let tx = tx.clone();
        async move {
            let Some(reader) = reader else { return };
            let mut lines = BufReader::new(reader).lines();
            while let Ok(Some(text)) = lines.next_line().await {
                let _ = tx.send(Event::Line { stream: stream.into(), text }).await;
            }
        }
    };
    let out = child.stdout.take().map(|s| Box::new(s) as Box<dyn tokio::io::AsyncRead + Unpin + Send>);
    let err = child.stderr.take().map(|s| Box::new(s) as Box<dyn tokio::io::AsyncRead + Unpin + Send>);
    let (_, _, status) = tokio::join!(pipe(out, "stdout"), pipe(err, "stderr"), child.wait());
    Ok(status?.code().unwrap_or(-1))
}
