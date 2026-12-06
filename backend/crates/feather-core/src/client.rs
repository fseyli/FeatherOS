//! How the web service (and the CLI) reach the agent.

use std::{path::PathBuf, sync::Arc, time::Duration};

use tokio::sync::mpsc;

use crate::{
    CoreError,
    exec::Output,
    ops::{self, Context},
    protocol::{Event, Op, TermIn},
    pty,
};

#[derive(Clone)]
pub enum AgentClient {
    /// Operations run inside this process with the same policy (development
    /// machines, or single-process installs without the agent).
    Embedded(Arc<Context>),
    /// Operations go to `feather-agent` over its Unix socket.
    Socket(PathBuf),
}

impl AgentClient {
    pub fn describe(&self) -> String {
        match self {
            AgentClient::Embedded(_) => "embedded".into(),
            AgentClient::Socket(path) => format!("socket {}", path.display()),
        }
    }

    /// Send an operation; events arrive on the returned channel, ending with a
    /// final event.
    pub async fn call(&self, op: Op) -> Result<mpsc::Receiver<Event>, CoreError> {
        let (tx, rx) = mpsc::channel(256);
        match self {
            AgentClient::Embedded(ctx) => {
                tokio::spawn(ops::execute(op, ctx.clone(), tx));
            }
            AgentClient::Socket(path) => socket::call(path, op, tx).await?,
        }
        Ok(rx)
    }

    /// Run a program through the policy and wait for its output.
    pub async fn run(&self, program: &str, args: &[String], stdin: Option<&str>, timeout: Duration) -> Result<Output, CoreError> {
        let op = Op::Run {
            program: program.into(),
            args: args.to_vec(),
            stdin: stdin.map(str::to_owned),
            timeout_secs: timeout.as_secs().max(1),
        };
        match finish(self.call(op).await?).await? {
            Event::Output { code, stdout, stderr } => Ok(Output { code, stdout, stderr }),
            other => Err(CoreError::internal(format!("unexpected agent reply {other:?}"))),
        }
    }

    /// Perform an action and return its JSON value (`null` for plain `ok`).
    pub async fn action(&self, op: Op) -> Result<serde_json::Value, CoreError> {
        match finish(self.call(op).await?).await? {
            Event::Ok => Ok(serde_json::Value::Null),
            Event::Value { value } => Ok(value),
            other => Err(CoreError::internal(format!("unexpected agent reply {other:?}"))),
        }
    }

    /// Open a host shell. Send [`TermIn`] on the returned sender; output and the
    /// final `exit` arrive on the receiver.
    pub async fn terminal(&self, cols: u16, rows: u16) -> Result<(mpsc::Sender<TermIn>, mpsc::Receiver<Event>), CoreError> {
        let (in_tx, in_rx) = mpsc::channel(64);
        let (out_tx, out_rx) = mpsc::channel(256);
        match self {
            AgentClient::Embedded(_) => {
                tokio::spawn(async move {
                    if let Err(error) = pty::session(pty::host_shell(), cols, rows, in_rx, out_tx.clone()).await {
                        let _ = out_tx.send(Event::Error { error }).await;
                    }
                });
            }
            AgentClient::Socket(path) => socket::terminal(path, cols, rows, in_rx, out_tx).await?,
        }
        Ok((in_tx, out_rx))
    }
}

/// Wait for the final event; an `error` event becomes `Err`.
async fn finish(mut rx: mpsc::Receiver<Event>) -> Result<Event, CoreError> {
    while let Some(ev) = rx.recv().await {
        if ev.is_final() {
            return match ev {
                Event::Error { error } => Err(error),
                other => Ok(other),
            };
        }
    }
    Err(CoreError::unavailable("the Feather agent closed the connection unexpectedly"))
}

#[cfg(unix)]
mod socket {
    use std::path::Path;

    use tokio::{io::BufReader, net::UnixStream, sync::mpsc};

    use super::*;
    use crate::{PROTOCOL_VERSION, protocol::Request, wire};

    async fn connect(path: &Path, op: Op) -> Result<UnixStream, CoreError> {
        let mut stream = UnixStream::connect(path).await.map_err(|e| {
            CoreError::unavailable(format!("the Feather agent is not running ({}: {e})", path.display()))
        })?;
        wire::write(&mut stream, &Request { version: PROTOCOL_VERSION, op }).await?;
        Ok(stream)
    }

    pub async fn call(path: &Path, op: Op, tx: mpsc::Sender<Event>) -> Result<(), CoreError> {
        let stream = connect(path, op).await?;
        tokio::spawn(async move {
            let mut reader = BufReader::new(stream);
            loop {
                match wire::read::<_, Event>(&mut reader).await {
                    Ok(Some(ev)) => {
                        let last = ev.is_final();
                        let _ = tx.send(ev).await;
                        if last {
                            return;
                        }
                    }
                    Ok(None) => break,
                    Err(error) => {
                        let _ = tx.send(Event::Error { error }).await;
                        return;
                    }
                }
            }
            let _ = tx.send(Event::Error { error: CoreError::unavailable("the Feather agent closed the connection") }).await;
        });
        Ok(())
    }

    pub async fn terminal(
        path: &Path,
        cols: u16,
        rows: u16,
        mut input: mpsc::Receiver<TermIn>,
        output: mpsc::Sender<Event>,
    ) -> Result<(), CoreError> {
        let stream = connect(path, Op::Terminal { cols, rows }).await?;
        let (read_half, mut write_half) = stream.into_split();
        tokio::spawn(async move {
            while let Some(msg) = input.recv().await {
                if wire::write(&mut write_half, &msg).await.is_err() {
                    break;
                }
            }
        });
        tokio::spawn(async move {
            let mut reader = BufReader::new(read_half);
            while let Ok(Some(ev)) = wire::read::<_, Event>(&mut reader).await {
                let last = ev.is_final();
                if output.send(ev).await.is_err() || last {
                    return;
                }
            }
        });
        Ok(())
    }
}

#[cfg(not(unix))]
mod socket {
    use std::path::Path;

    use super::*;

    pub async fn call(_: &Path, _: Op, _: mpsc::Sender<Event>) -> Result<(), CoreError> {
        Err(CoreError::unavailable("the Feather agent socket is only available on Linux"))
    }

    pub async fn terminal(_: &Path, _: u16, _: u16, _: mpsc::Receiver<TermIn>, _: mpsc::Sender<Event>) -> Result<(), CoreError> {
        Err(CoreError::unavailable("the Feather agent socket is only available on Linux"))
    }
}
