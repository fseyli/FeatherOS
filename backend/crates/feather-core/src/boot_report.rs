//! "Why did my server restart?" — explains the previous shutdown from the
//! journal of the previous boot and any kernel crash records (pstore), using
//! fixed rules only. When the logs don't say, the report says so.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestartCause {
    /// Someone or something asked for a restart.
    CleanReboot,
    /// Switched off on purpose, then switched on again.
    CleanShutdown,
    /// The UPS ran low and the server shut itself down.
    UpsShutdown,
    /// The CPU or a sensor hit its critical temperature.
    Overheat,
    /// The hardware watchdog restarted a frozen system.
    Watchdog,
    /// The kernel crashed (panic / oops recorded).
    KernelCrash,
    /// The log just stops: power cut, plug pulled or a hard freeze.
    PowerLoss,
    /// No log of the previous boot is kept on this server.
    NoHistory,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryKill {
    pub at: Option<i64>,
    pub process: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BootReport {
    pub cause: RestartCause,
    /// True when nobody asked for the restart.
    pub unexpected: bool,
    pub title: String,
    pub detail: String,
    /// Time of the last line the previous boot wrote (unix seconds).
    pub last_log_at: Option<i64>,
    /// The log lines the explanation rests on (at most 8).
    pub evidence: Vec<String>,
    /// Processes Linux stopped for lack of memory, in the previous boot.
    pub memory_kills: Vec<MemoryKill>,
    /// Kernel crash text, when the firmware kept one (trimmed).
    pub crash_excerpt: Option<String>,
}

/// One journal line in `short-unix` form: "<unix.micro> <host> <ident>: <message>".
fn split_line(line: &str) -> (Option<i64>, &str) {
    let mut parts = line.splitn(2, ' ');
    let ts = parts.next().and_then(|t| t.split('.').next()).and_then(|s| s.parse::<i64>().ok());
    match ts {
        Some(t) => (Some(t), parts.next().unwrap_or("")),
        None => (None, line),
    }
}

fn has(msg: &str, needles: &[&str]) -> bool {
    let low = msg.to_ascii_lowercase();
    needles.iter().any(|n| low.contains(n))
}

/// "Out of memory: Killed process 1234 (immich) ..." or "oom-kill:...,task=immich,pid=..."
fn memory_kill(msg: &str) -> Option<String> {
    if let Some(i) = msg.find("Killed process") {
        let rest = &msg[i..];
        let (a, b) = (rest.find('(')?, rest.find(')')?);
        if b > a + 1 {
            return Some(rest[a + 1..b].to_string());
        }
    }
    if let Some(i) = msg.find("task=") {
        let name: String = msg[i + 5..].chars().take_while(|c| *c != ',' && !c.is_whitespace()).collect();
        if !name.is_empty() {
            return Some(name);
        }
    }
    None
}

/// Works out why the previous boot ended.
///
/// * `tail` — the last few hundred journal lines of the previous boot (`journalctl -b -1 -n 400 -o short-unix`).
/// * `kernel_warnings` — previous-boot lines matching OOM / thermal / watchdog / panic.
/// * `pstore` — kernel crash records kept by the firmware (file contents).
pub fn analyse(tail: &[String], kernel_warnings: &[String], pstore: &[String]) -> BootReport {
    let mut memory_kills = Vec::new();
    for line in kernel_warnings.iter().chain(tail.iter()) {
        let (at, msg) = split_line(line);
        if has(msg, &["out of memory", "oom-kill"])
            && let Some(p) = memory_kill(msg)
            && !memory_kills.iter().any(|k: &MemoryKill| k.process == p && k.at == at)
        {
            memory_kills.push(MemoryKill { at, process: p });
        }
    }
    memory_kills.truncate(10);

    if tail.is_empty() && pstore.is_empty() {
        return BootReport {
            cause: RestartCause::NoHistory,
            unexpected: false,
            title: "No record of the previous start".into(),
            detail: "This server doesn't keep logs between restarts yet, so Feather can't tell why it last restarted. \
                     Feather turns this on during setup; it applies from the next restart."
                .into(),
            last_log_at: None,
            evidence: vec![],
            memory_kills,
            crash_excerpt: None,
        };
    }

    let last_log_at = tail.iter().rev().find_map(|l| split_line(l).0);
    let window: Vec<&String> = tail.iter().rev().take(150).collect();
    let find = |needles: &[&str]| -> Vec<String> {
        window
            .iter()
            .filter(|l| has(split_line(l).1, needles))
            .take(4)
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect()
    };

    let crash_text = pstore.iter().find(|p| has(p, &["kernel panic", "oops", "bug:", "general protection fault"]));
    let crash_excerpt = crash_text.map(|t| {
        let lines: Vec<&str> = t.lines().filter(|l| !l.trim().is_empty()).collect();
        let start = lines.iter().position(|l| has(l, &["kernel panic", "oops", "bug:", "general protection"])).unwrap_or(0);
        lines[start..].iter().take(20).copied().collect::<Vec<_>>().join("\n")
    });

    let ups = find(&["power-fail shutdown", "on battery", "ups battery", "upsmon", "fsd"]);
    let shutdown = find(&[
        "reached target system power off",
        "reached target system reboot",
        "reached target reboot",
        "reached target power-off",
        "system is rebooting",
        "system is powering down",
        "reboot: restarting system",
        "reboot: power down",
        "systemd-shutdown",
        "shutting down.",
    ]);
    let rebooted = shutdown.iter().any(|l| has(l, &["reboot", "restarting"]));
    let thermal = find(&["critical temperature", "thermal shutdown", "temperature above threshold", "overheat"]);
    let watchdog = find(&["watchdog did not stop", "watchdog timeout", "hard lockup", "soft lockup", "hung_task"]);
    let panic = find(&["kernel panic", "oops:", "general protection fault"]);

    let (cause, title, detail, evidence) = if crash_text.is_some() || !panic.is_empty() {
        (
            RestartCause::KernelCrash,
            "The system crashed".to_string(),
            "Linux hit a fatal error and the server restarted. The crash report is below and in the support bundle; \
             repeated crashes usually point to a driver, failing RAM or a kernel update."
                .to_string(),
            panic,
        )
    } else if !ups.is_empty() && !shutdown.is_empty() {
        (
            RestartCause::UpsShutdown,
            "Shut down by the UPS during a power cut".to_string(),
            "The power went out and the UPS battery ran low, so the server shut itself down safely.".to_string(),
            ups,
        )
    } else if !thermal.is_empty() {
        (
            RestartCause::Overheat,
            "The server got too hot".to_string(),
            "A temperature sensor reached its critical limit and the system stopped to protect the hardware. \
             Check the fans and airflow."
                .to_string(),
            thermal,
        )
    } else if !shutdown.is_empty() {
        if rebooted {
            (
                RestartCause::CleanReboot,
                "Restarted on request".to_string(),
                "The server was restarted normally (from Feather, an update or the command line).".to_string(),
                shutdown,
            )
        } else {
            (
                RestartCause::CleanShutdown,
                "Shut down on request".to_string(),
                "The server was shut down normally and switched on again later.".to_string(),
                shutdown,
            )
        }
    } else if !watchdog.is_empty() {
        (
            RestartCause::Watchdog,
            "The system froze and was restarted".to_string(),
            "The system stopped responding and the hardware watchdog restarted it.".to_string(),
            watchdog,
        )
    } else {
        let last: Vec<String> = tail.iter().rev().take(3).rev().cloned().collect();
        (
            RestartCause::PowerLoss,
            "Lost power or was switched off at the plug".to_string(),
            "The log simply stops: no shutdown was recorded. That usually means a power cut, the plug being pulled \
             or a hard freeze. A UPS would let Feather shut down safely next time."
                .to_string(),
            last,
        )
    };

    let unexpected = !matches!(cause, RestartCause::CleanReboot | RestartCause::CleanShutdown);
    let mut evidence = evidence;
    evidence.truncate(8);
    BootReport { cause, unexpected, title, detail, last_log_at, evidence, memory_kills, crash_excerpt }
}

/// Reads the previous boot's journal and pstore on the host (root only).
pub async fn probe_host() -> BootReport {
    async fn journal(args: &[&str]) -> Vec<String> {
        match tokio::process::Command::new("journalctl").args(args).output().await {
            Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).lines().map(str::to_string).collect(),
            _ => Vec::new(),
        }
    }
    let tail = journal(&["-b", "-1", "-n", "400", "-o", "short-unix", "--no-pager", "-q"]).await;
    let warnings = journal(&[
        "-b",
        "-1",
        "-k",
        "-o",
        "short-unix",
        "--no-pager",
        "-q",
        "--grep",
        "Out of memory|oom-kill|critical temperature|watchdog|Kernel panic|hard lockup",
    ])
    .await;
    let mut pstore = Vec::new();
    if let Ok(mut dir) = tokio::fs::read_dir("/sys/fs/pstore").await {
        while let Ok(Some(entry)) = dir.next_entry().await {
            if let Ok(text) = tokio::fs::read_to_string(entry.path()).await {
                pstore.push(text);
            }
        }
    }
    analyse(&tail, &warnings, &pstore)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn clean_reboot() {
        let r = analyse(
            &lines(&["1700000000.1 srv systemd[1]: Stopping docker...", "1700000005.2 srv systemd[1]: Reached target System Reboot."]),
            &[],
            &[],
        );
        assert_eq!(r.cause, RestartCause::CleanReboot);
        assert!(!r.unexpected);
        assert_eq!(r.last_log_at, Some(1700000005));
    }

    #[test]
    fn power_loss_when_log_just_stops() {
        let r = analyse(&lines(&["1700000000.1 srv dockerd[9]: ok", "1700000060.0 srv kernel: eth0 link up"]), &[], &[]);
        assert_eq!(r.cause, RestartCause::PowerLoss);
        assert!(r.unexpected);
    }

    #[test]
    fn ups_shutdown_beats_plain_shutdown() {
        let r = analyse(
            &lines(&[
                "1700000000.1 srv upsmon[5]: UPS ups@localhost on battery",
                "1700000300.1 srv upsmon[5]: Executing automatic power-fail shutdown",
                "1700000310.1 srv systemd[1]: Reached target System Power Off.",
            ]),
            &[],
            &[],
        );
        assert_eq!(r.cause, RestartCause::UpsShutdown);
    }

    #[test]
    fn crash_record_and_memory_kills() {
        let r = analyse(
            &lines(&["1700000000.1 srv kernel: something"]),
            &lines(&["1699999000.5 srv kernel: Out of memory: Killed process 4242 (immich-server) total-vm:123kB"]),
            &lines(&["<0>[ 12.3] Kernel panic - not syncing: Fatal exception\n<0>[ 12.4] CPU: 2 PID: 1"]),
        );
        assert_eq!(r.cause, RestartCause::KernelCrash);
        assert_eq!(r.memory_kills.len(), 1);
        assert_eq!(r.memory_kills[0].process, "immich-server");
        assert!(r.crash_excerpt.unwrap().starts_with("<0>[ 12.3] Kernel panic"));
    }

    #[test]
    fn no_history() {
        assert_eq!(analyse(&[], &[], &[]).cause, RestartCause::NoHistory);
    }
}
