//! Host shell on a pseudo-terminal, driven through channels so it can be
//! bridged to a WebSocket (embedded mode) or the agent socket.

use std::io::{Read, Write};

use base64::{Engine, engine::general_purpose::STANDARD as B64};
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use tokio::sync::mpsc;

use crate::{
    CoreError,
    protocol::{Event, TermIn},
};

pub fn size(cols: u16, rows: u16) -> PtySize {
    PtySize { cols: cols.clamp(10, 500), rows: rows.clamp(4, 200), pixel_width: 0, pixel_height: 0 }
}

/// The administrator's login shell on the host.
pub fn host_shell() -> CommandBuilder {
    let mut cmd = if cfg!(windows) {
        CommandBuilder::new("powershell.exe")
    } else {
        let shell = ["/bin/bash", "/bin/sh"].into_iter().find(|s| std::path::Path::new(s).exists()).unwrap_or("/bin/sh");
        let mut c = CommandBuilder::new(shell);
        c.arg("-l");
        if let Some(home) = std::env::var_os("HOME").filter(|h| std::path::Path::new(h).is_dir()) {
            c.cwd(home);
        } else if std::path::Path::new("/root").is_dir() {
            c.cwd("/root");
        }
        c
    };
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    cmd
}

/// Run `command` on a new PTY until it exits or `input` closes. Output goes
/// to `output` as [`Event::TermOut`], followed by a final [`Event::Exit`].
pub async fn session(
    command: CommandBuilder,
    cols: u16,
    rows: u16,
    mut input: mpsc::Receiver<TermIn>,
    output: mpsc::Sender<Event>,
) -> Result<(), CoreError> {
    let pty = native_pty_system().openpty(size(cols, rows)).map_err(|e| CoreError::internal(format!("cannot open a terminal: {e}")))?;
    let mut child = pty.slave.spawn_command(command).map_err(|e| CoreError::internal(format!("cannot start the shell: {e}")))?;
    drop(pty.slave);
    let master: Box<dyn MasterPty + Send> = pty.master;
    let (Ok(mut reader), Ok(mut writer)) = (master.try_clone_reader(), master.take_writer()) else {
        let _ = child.kill();
        return Err(CoreError::internal("cannot attach to the terminal"));
    };

    // PTY I/O is blocking, so it runs on dedicated threads.
    let (out_tx, mut out_rx) = mpsc::channel::<Vec<u8>>(64);
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if out_tx.blocking_send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    let (in_tx, mut in_rx) = mpsc::channel::<Vec<u8>>(64);
    std::thread::spawn(move || {
        while let Some(bytes) = in_rx.blocking_recv() {
            if writer.write_all(&bytes).and_then(|_| writer.flush()).is_err() {
                break;
            }
        }
    });

    let mut killer = child.clone_killer();
    loop {
        tokio::select! {
            bytes = out_rx.recv() => match bytes {
                Some(bytes) => {
                    if output.send(Event::TermOut { data: B64.encode(bytes) }).await.is_err() {
                        let _ = killer.kill();
                        return Ok(());
                    }
                }
                None => break, // shell exited
            },
            msg = input.recv() => match msg {
                Some(TermIn::Input { data }) => {
                    if let Ok(bytes) = B64.decode(data) {
                        if in_tx.send(bytes).await.is_err() {
                            break;
                        }
                    }
                }
                Some(TermIn::Resize { cols, rows }) => {
                    let _ = master.resize(size(cols, rows));
                }
                None => {
                    let _ = killer.kill();
                    return Ok(());
                }
            },
        }
    }
    let _ = killer.kill();
    let code = tokio::task::spawn_blocking(move || child.wait().map(|s| s.exit_code() as i32).unwrap_or(1)).await.unwrap_or(1);
    let _ = output.send(Event::Exit { code }).await;
    Ok(())
}
