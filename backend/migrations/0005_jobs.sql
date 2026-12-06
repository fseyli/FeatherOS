-- Long-running operations (app actions, system updates, …) and their output.
-- Jobs outlive the browser tab that started them; on start-up any job still
-- marked running is set to 'interrupted' because its process did not survive.

CREATE TABLE jobs (
    id          TEXT    PRIMARY KEY,
    kind        TEXT    NOT NULL,
    title       TEXT    NOT NULL,
    target      TEXT,
    state       TEXT    NOT NULL CHECK (state IN ('running', 'succeeded', 'failed', 'interrupted')),
    created_by  TEXT,
    created_at  INTEGER NOT NULL,
    finished_at INTEGER,
    exit_code   INTEGER,
    error       TEXT,
    lines       INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX jobs_created ON jobs (created_at DESC);

CREATE TABLE job_log (
    job_id TEXT    NOT NULL REFERENCES jobs (id) ON DELETE CASCADE,
    seq    INTEGER NOT NULL,
    ts     INTEGER NOT NULL,
    stream TEXT    NOT NULL,
    text   TEXT    NOT NULL,
    PRIMARY KEY (job_id, seq)
);
