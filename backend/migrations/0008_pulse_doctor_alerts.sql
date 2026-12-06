-- M6: Pulse bounded metrics history, unified event timeline,
-- notification channels (with quiet hours), and Doctor fix audit log.

CREATE TABLE IF NOT EXISTS metrics_samples (
    ts          INTEGER PRIMARY KEY,
    cpu_pct     REAL    NOT NULL,
    mem_pct     REAL    NOT NULL,
    temp_c      REAL,
    rx_bps      INTEGER NOT NULL DEFAULT 0,
    tx_bps      INTEGER NOT NULL DEFAULT 0,
    load_1      REAL    NOT NULL DEFAULT 0.0,
    power_watts REAL
);

CREATE TABLE IF NOT EXISTS metrics_hourly (
    ts          INTEGER PRIMARY KEY,
    cpu_avg     REAL    NOT NULL,
    cpu_max     REAL    NOT NULL,
    mem_avg     REAL    NOT NULL,
    mem_max     REAL    NOT NULL,
    temp_max    REAL,
    rx_bps_avg  INTEGER NOT NULL DEFAULT 0,
    tx_bps_avg  INTEGER NOT NULL DEFAULT 0,
    power_avg   REAL,
    sample_count INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE IF NOT EXISTS system_events (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    ts           INTEGER NOT NULL,
    severity     TEXT    NOT NULL CHECK (severity IN ('info', 'warning', 'critical')),
    category     TEXT    NOT NULL,
    title        TEXT    NOT NULL,
    detail       TEXT,
    acknowledged INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_system_events_ts ON system_events (ts DESC);

CREATE TABLE IF NOT EXISTS notification_channels (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    name             TEXT    NOT NULL UNIQUE,
    kind             TEXT    NOT NULL CHECK (kind IN ('ntfy', 'webhook', 'email')),
    target           TEXT    NOT NULL,
    secret           TEXT,
    min_severity     TEXT    NOT NULL DEFAULT 'warning' CHECK (min_severity IN ('info', 'warning', 'critical')),
    enabled          INTEGER NOT NULL DEFAULT 1,
    quiet_start_hour INTEGER,
    quiet_end_hour   INTEGER,
    created_at       INTEGER NOT NULL,
    last_sent_at     INTEGER,
    last_error       TEXT
);

CREATE TABLE IF NOT EXISTS doctor_fixes_log (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    ts        INTEGER NOT NULL,
    rule_id   TEXT    NOT NULL,
    action_id TEXT    NOT NULL,
    status    TEXT    NOT NULL,
    detail    TEXT,
    username  TEXT
);
