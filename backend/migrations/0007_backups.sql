-- Feather OS M5: Feather Time unified backup destinations, jobs, and run history.
-- Repository passwords are NEVER stored in SQLite; they live in root-only
-- keyfiles managed by feather-agent under /var/lib/feather-agent/backup-keys/.

CREATE TABLE backup_destinations (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    name             TEXT    NOT NULL UNIQUE,
    kind             TEXT    NOT NULL CHECK (kind IN ('local', 'usb', 'sftp', 's3', 'feather')),
    target           TEXT    NOT NULL,
    offsite          INTEGER NOT NULL DEFAULT 0,
    key_id           TEXT    NOT NULL UNIQUE,
    created_at       INTEGER NOT NULL,
    last_verified_at INTEGER,
    last_verify_ok   INTEGER
);

CREATE TABLE backup_jobs (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    name               TEXT    NOT NULL UNIQUE,
    destination_id     INTEGER NOT NULL REFERENCES backup_destinations(id) ON DELETE CASCADE,
    source_paths       TEXT    NOT NULL, -- JSON array of paths under /DATA or /var/lib/featheros
    app_aware          INTEGER NOT NULL DEFAULT 1,
    schedule           TEXT    NOT NULL DEFAULT 'daily' CHECK (schedule IN ('manual', 'hourly', 'daily', 'weekly', 'monthly')),
    keep_daily         INTEGER NOT NULL DEFAULT 7,
    keep_weekly        INTEGER NOT NULL DEFAULT 4,
    keep_monthly       INTEGER NOT NULL DEFAULT 6,
    enabled            INTEGER NOT NULL DEFAULT 1,
    last_run_at        INTEGER,
    last_status        TEXT    NOT NULL DEFAULT 'never' CHECK (last_status IN ('never', 'running', 'success', 'partial', 'failed')),
    last_summary       TEXT,
    last_bytes         INTEGER,
    last_duration_secs INTEGER
);

CREATE TABLE backup_runs (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id          INTEGER REFERENCES backup_jobs(id) ON DELETE SET NULL,
    destination_id  INTEGER REFERENCES backup_destinations(id) ON DELETE SET NULL,
    kind            TEXT    NOT NULL CHECK (kind IN ('backup', 'verify', 'drill', 'restore')),
    status          TEXT    NOT NULL CHECK (status IN ('running', 'success', 'partial', 'failed')),
    started_at      INTEGER NOT NULL,
    finished_at     INTEGER,
    bytes_processed INTEGER,
    snapshot_id     TEXT,
    summary         TEXT
);
CREATE INDEX idx_backup_runs_started ON backup_runs (started_at DESC);
