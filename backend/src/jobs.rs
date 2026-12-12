//! Persistent jobs: long-running operations whose state and output are kept
//! in SQLite, so they can be followed from any tab and reviewed later.
//!
//! A job is fed by a channel of [`RunEvent`]s from the work it tracks (a
//! compose action, apt, …). The tracker stores every line, broadcasts it to
//! live subscribers and records how the job ended. Processes do not survive a
//! restart of this service, so jobs still marked `running` at start-up are
//! marked `interrupted` — never reported as succeeded.

use std::{collections::HashMap, sync::Mutex};

use argon2::password_hash::rand_core::{OsRng, RngCore};
use serde::Serialize;
use sqlx::SqlitePool;
use tokio::sync::{broadcast, mpsc};

use crate::{api::stacks::RunEvent, db, error::ApiResult};

/// Lines kept per job; later output is counted but not stored.
const MAX_LINES: i64 = 20_000;
/// Finished jobs kept in the history.
const KEEP_JOBS: i64 = 300;

/// What subscribers receive. Serialises like [`RunEvent`] so existing clients
/// keep working; `job` is sent first with the job's id.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum JobEvent {
    Job { id: String },
    Line { seq: i64, stream: String, text: String },
    Done { code: i32 },
    Error { message: String },
}

impl JobEvent {
    fn seq(&self) -> i64 {
        match self {
            JobEvent::Line { seq, .. } => *seq,
            _ => i64::MAX,
        }
    }
    pub fn is_final(&self) -> bool {
        matches!(self, JobEvent::Done { .. } | JobEvent::Error { .. })
    }
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub target: Option<String>,
    /// running, succeeded, failed or interrupted.
    pub state: String,
    pub created_by: Option<String>,
    pub created_at: i64,
    pub finished_at: Option<i64>,
    pub exit_code: Option<i64>,
    pub error: Option<String>,
    pub lines: i64,
    pub cancellable: bool,
    pub cancel_requested: bool,
    pub stopped: bool,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct LogLine {
    pub seq: i64,
    pub ts: i64,
    pub stream: String,
    pub text: String,
}

pub struct Jobs {
    db: SqlitePool,
    live: Mutex<HashMap<String, broadcast::Sender<JobEvent>>>,
    controls: Mutex<HashMap<String, tokio::sync::watch::Sender<bool>>>,
}

impl Jobs {
    pub fn new(db: SqlitePool) -> Self {
        Self {
            db,
            live: Mutex::new(HashMap::new()),
            controls: Mutex::new(HashMap::new()),
        }
    }

    /// Mark jobs left running by a previous process as interrupted.
    pub async fn recover(&self) -> ApiResult<u64> {
        let mut tx = self.db.begin().await?;
        let done = sqlx::query(
            "UPDATE jobs SET state = 'interrupted', finished_at = ?, error = 'Feather restarted while this job was running; its outcome is unknown' WHERE state = 'running'",
        )
        .bind(db::now())
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE backup_runs SET status='partial', finished_at=?, summary='Daemon restarted; outcome unknown' WHERE status='running'").bind(db::now()).execute(&mut *tx).await?;
        sqlx::query("UPDATE backup_jobs SET last_status='partial', last_summary='Daemon restarted; outcome unknown' WHERE last_status='running'").execute(&mut *tx).await?;
        sqlx::query("UPDATE ha_replications SET last_status='partial',last_summary='Daemon restarted; transfer outcome unknown' WHERE last_status='running'").execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(done.rows_affected())
    }

    /// Track the work behind `events` as a new job and return its id.
    pub async fn start(
        self: &std::sync::Arc<Self>,
        kind: &str,
        title: &str,
        target: Option<&str>,
        user: Option<&str>,
        events: mpsc::Receiver<RunEvent>,
    ) -> ApiResult<String> {
        self.start_controlled(kind,title,target,user,events,None).await
    }

    pub async fn start_controlled(self: &std::sync::Arc<Self>, kind: &str, title: &str, target: Option<&str>, user: Option<&str>,
        mut events: mpsc::Receiver<RunEvent>, control: Option<tokio::sync::watch::Sender<bool>>,
    ) -> ApiResult<String> {
        let mut raw = [0u8; 12];
        OsRng.fill_bytes(&mut raw);
        let id: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        sqlx::query("INSERT INTO jobs (id, kind, title, target, state, created_by, created_at,cancellable) VALUES (?, ?, ?, ?, 'running', ?, ?, ?)")
            .bind(&id)
            .bind(kind)
            .bind(title)
            .bind(target)
            .bind(user)
            .bind(db::now())
            .bind(control.is_some())
            .execute(&self.db)
            .await?;
        let (tx, _) = broadcast::channel(1024);
        self.live.lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone(), tx.clone());

        let jobs = self.clone();
        let job_id = id.clone();
        if let Some(control) = control { self.controls.lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone(), control); }
        tokio::spawn(async move {
            let mut remaining = 1024 * 1024usize;
            let mut seq = 0i64;
            let mut outcome: Option<JobEvent> = None;
            let mut stopped = false;
            while let Some(event) = events.recv().await {
                match event {
                    RunEvent::Line { stream, mut text } => {
                        seq += 1;
                        if text.len() > 8192 {
                            let mut end = 8192;
                            while !text.is_char_boundary(end) { end -= 1; }
                            text.truncate(end);
                        }
                        if seq <= MAX_LINES && text.len() < remaining {
                            remaining -= text.len() + 1;
                            let stored = sqlx::query("INSERT INTO job_log (job_id, seq, ts, stream, text) VALUES (?, ?, ?, ?, ?)")
                                .bind(&job_id)
                                .bind(seq)
                                .bind(db::now())
                                .bind(stream)
                                .bind(&text)
                                .execute(&jobs.db)
                                .await;
                            if let Err(err) = stored {
                                tracing::warn!(error = %err, "cannot store job output");
                            }
                        }
                        let _ = tx.send(JobEvent::Line { seq, stream: stream.to_owned(), text });
                    }
                    RunEvent::Stopped => {
                        stopped = true;
                        outcome = Some(JobEvent::Error {message:"Worker stopped before deploying the update".into()});
                        break;
                    }
                    RunEvent::Done { code } => {
                        outcome = Some(JobEvent::Done { code });
                        break;
                    }
                    RunEvent::Error { message } => {
                        outcome = Some(JobEvent::Error { message });
                        break;
                    }
                }
            }
            let outcome = outcome.unwrap_or_else(|| JobEvent::Error { message: "the job ended without reporting a result".into() });
            let (state, code, error) = match &outcome {
                JobEvent::Done { code: 0 } => ("succeeded", Some(0), None),
                JobEvent::Done { code } => ("failed", Some(*code), Some(format!("exited with code {code}"))),
                JobEvent::Error { message } => ("failed", None, Some(message.clone())),
                _ => unreachable!(),
            };
            let saved = sqlx::query("UPDATE jobs SET state = ?, finished_at = ?, exit_code = ?, error = ?, lines = ?, stopped=? WHERE id = ?")
                .bind(if stopped { "interrupted" } else { state })
                .bind(db::now())
                .bind(code)
                .bind(error)
                .bind(seq)
                .bind(stopped)
                .bind(&job_id)
                .execute(&jobs.db)
                .await;
            if let Err(err) = saved {
                tracing::error!(error = %err, job = %job_id, "cannot record the job result");
                let _ = tx.send(JobEvent::Error { message: "Could not persist the job result".into() });
            } else {
                let _ = tx.send(outcome);
            }
            jobs.live.lock().unwrap_or_else(|e| e.into_inner()).remove(&job_id);
            jobs.controls.lock().unwrap_or_else(|e| e.into_inner()).remove(&job_id);
            jobs.prune().await;
        });
        Ok(id)
    }

    pub async fn cancel(&self, id: &str, _by: &str) -> ApiResult<bool> {
        let control = self.controls.lock().unwrap_or_else(|e| e.into_inner()).get(id).cloned();
        let Some(control) = control else { return Ok(false) };
        let updated = sqlx::query("UPDATE jobs SET cancel_requested=1 WHERE id=? AND state='running' AND cancellable=1")
            .bind(id).execute(&self.db).await?;
        Ok(updated.rows_affected()==1 && control.send(true).is_ok())
    }

    async fn prune(&self) {
        let _ = sqlx::query(
            "DELETE FROM jobs WHERE state != 'running' AND id NOT IN (SELECT id FROM jobs ORDER BY created_at DESC LIMIT ?)",
        )
        .bind(KEEP_JOBS)
        .execute(&self.db)
        .await;
    }

    pub async fn list(&self, limit: i64) -> ApiResult<Vec<Job>> {
        Ok(sqlx::query_as("SELECT * FROM jobs ORDER BY created_at DESC, rowid DESC LIMIT ?").bind(limit.clamp(1, 300)).fetch_all(&self.db).await?)
    }

    pub async fn get(&self, id: &str) -> ApiResult<Option<Job>> {
        Ok(sqlx::query_as("SELECT * FROM jobs WHERE id = ?").bind(id).fetch_optional(&self.db).await?)
    }

    pub async fn log(&self, id: &str, after: i64, limit: i64) -> ApiResult<Vec<LogLine>> {
        Ok(sqlx::query_as("SELECT seq, ts, stream, text FROM job_log WHERE job_id = ? AND seq > ? ORDER BY seq LIMIT ?")
            .bind(id)
            .bind(after)
            .bind(limit.clamp(1, 20_000))
            .fetch_all(&self.db)
            .await?)
    }

    /// Everything a new subscriber needs: stored lines, then live events.
    /// Returns `None` if the job does not exist.
    pub async fn follow(&self, id: &str) -> ApiResult<Option<mpsc::Receiver<JobEvent>>> {
        // Subscribe before reading the backlog so nothing falls in between;
        // duplicates are dropped by sequence number.
        let live = self.live.lock().unwrap_or_else(|e| e.into_inner()).get(id).map(|tx| tx.subscribe());
        let Some(job) = self.get(id).await? else { return Ok(None) };
        let backlog = self.log(id, 0, MAX_LINES).await?;
        let (tx, rx) = mpsc::channel(512);
        let id = id.to_owned();
        tokio::spawn(async move {
            let _ = tx.send(JobEvent::Job { id }).await;
            let mut last = 0;
            for line in backlog {
                last = line.seq;
                if tx.send(JobEvent::Line { seq: line.seq, stream: line.stream, text: line.text }).await.is_err() {
                    return;
                }
            }
            if let Some(mut live) = live {
                loop {
                    match live.recv().await {
                        Ok(event) if event.seq() > last || event.is_final() => {
                            let end = event.is_final();
                            if tx.send(event).await.is_err() || end {
                                return;
                            }
                        }
                        Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
            // Finished (or finished while we read): report the stored result.
            let _ = tx.send(final_event(&job)).await;
        });
        Ok(Some(rx))
    }
}

fn final_event(job: &Job) -> JobEvent {
    match (job.state.as_str(), job.exit_code) {
        ("succeeded", _) => JobEvent::Done { code: 0 },
        ("failed", Some(code)) => JobEvent::Done { code: code as i32 },
        ("running", _) => JobEvent::Error { message: "lost track of this job".into() },
        _ => JobEvent::Error { message: job.error.clone().unwrap_or_else(|| "the job did not finish".into()) },
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    async fn memory_db() -> SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        pool
    }

    async fn wait_finished(jobs: &Jobs, id: &str) -> Job {
        for _ in 0..200 {
            let job = jobs.get(id).await.unwrap().unwrap();
            if job.state != "running" {
                return job;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("job did not finish");
    }

    #[tokio::test]
    async fn records_output_and_result() {
        let jobs = Arc::new(Jobs::new(memory_db().await));
        let (tx, rx) = mpsc::channel(8);
        let id = jobs.start("test", "Test job", None, Some("alex"), rx).await.unwrap();
        tx.send(RunEvent::Line { stream: "stdout", text: "one".into() }).await.unwrap();
        tx.send(RunEvent::Line { stream: "stderr", text: "two".into() }).await.unwrap();
        tx.send(RunEvent::Done { code: 3 }).await.unwrap();
        let job = wait_finished(&jobs, &id).await;
        assert_eq!(job.state, "failed");
        assert_eq!(job.exit_code, Some(3));
        assert_eq!(job.lines, 2);
        let log = jobs.log(&id, 0, 100).await.unwrap();
        assert_eq!(log.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["one", "two"]);

        // A late subscriber gets the whole story.
        let mut rx = jobs.follow(&id).await.unwrap().unwrap();
        let mut seen = vec![];
        while let Some(ev) = rx.recv().await {
            seen.push(serde_json::to_value(&ev).unwrap()["type"].as_str().unwrap().to_owned());
        }
        assert_eq!(seen, ["job", "line", "line", "done"]);
    }

    #[tokio::test]
    async fn silent_end_is_a_failure_and_restart_interrupts() {
        let jobs = Arc::new(Jobs::new(memory_db().await));
        let (tx, rx) = mpsc::channel(8);
        let id = jobs.start("test", "Dropped", None, None, rx).await.unwrap();
        drop(tx);
        assert_eq!(wait_finished(&jobs, &id).await.state, "failed");

        let (_keep, rx) = mpsc::channel::<RunEvent>(8);
        let id = jobs.start("test", "Interrupted", None, None, rx).await.unwrap();
        assert_eq!(jobs.recover().await.unwrap(),1);
        let interrupted = jobs.get(&id).await.unwrap().unwrap();
        assert_eq!(interrupted.state,"interrupted");
        assert!(!interrupted.stopped);
    }

    #[tokio::test]
    async fn cancellation_waits_for_worker_confirmation() {
        let jobs = Arc::new(Jobs::new(memory_db().await));
        let (events, rx) = mpsc::channel::<RunEvent>(8);
        let (signal, observed) = tokio::sync::watch::channel(false);
        let id = jobs.start_controlled("test", "Long op", None, Some("admin"), rx,Some(signal)).await.unwrap();
        assert!(jobs.cancel(&id, "admin").await.unwrap());
        assert!(*observed.borrow());
        assert_eq!(jobs.get(&id).await.unwrap().unwrap().state, "running");
        events.send(RunEvent::Stopped).await.unwrap();
        assert!(wait_finished(&jobs,&id).await.stopped);
        assert!(!jobs.cancel(&id, "admin").await.unwrap());
    }
}
