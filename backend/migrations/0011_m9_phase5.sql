-- M9 (Spec Phase 5): Maintenance windows & energy scheduling, ransomware tripwire
-- canaries, storage tiering policies, HA replication rules, and Feather Lab sandboxes.

CREATE TABLE IF NOT EXISTS maintenance_windows (
    id              INTEGER PRIMARY KEY CHECK (id = 1),
    start_hour      INTEGER NOT NULL DEFAULT 2,
    end_hour        INTEGER NOT NULL DEFAULT 5,
    energy_mode     TEXT    NOT NULL DEFAULT 'balanced' CHECK (energy_mode IN ('balanced', 'quiet_day', 'night_heavy', 'offpeak_only')),
    rtcwake_enabled INTEGER NOT NULL DEFAULT 0,
    wake_hour       INTEGER NOT NULL DEFAULT 6,
    shutdown_hour   INTEGER NOT NULL DEFAULT 23,
    enabled         INTEGER NOT NULL DEFAULT 1,
    updated_at      INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS ransomware_canaries (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    share_path      TEXT    NOT NULL UNIQUE,
    canary_relpath  TEXT    NOT NULL,
    sha256_expected TEXT    NOT NULL,
    status          TEXT    NOT NULL DEFAULT 'armed' CHECK (status IN ('armed', 'triggered', 'missing')),
    last_checked_at INTEGER,
    triggered_at    INTEGER,
    created_at      INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS storage_tier_policies (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    name             TEXT    NOT NULL UNIQUE,
    hot_path         TEXT    NOT NULL,
    cold_path        TEXT    NOT NULL,
    min_age_days     INTEGER NOT NULL DEFAULT 30,
    min_size_mb      INTEGER NOT NULL DEFAULT 50,
    dry_run          INTEGER NOT NULL DEFAULT 1,
    enabled          INTEGER NOT NULL DEFAULT 1,
    last_run_at      INTEGER,
    last_moved_count INTEGER NOT NULL DEFAULT 0,
    last_summary     TEXT,
    created_at       INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS ha_replications (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    name         TEXT    NOT NULL UNIQUE,
    peer_id      INTEGER NOT NULL REFERENCES mesh_peers(id) ON DELETE CASCADE,
    source_path  TEXT    NOT NULL,
    target_path  TEXT    NOT NULL,
    schedule     TEXT    NOT NULL DEFAULT 'daily',
    mode         TEXT    NOT NULL DEFAULT 'restic_sync' CHECK (mode IN ('zfs_send', 'restic_sync', 'blueprint_sync')),
    enabled      INTEGER NOT NULL DEFAULT 1,
    last_sync_at INTEGER,
    last_status  TEXT    NOT NULL DEFAULT 'never',
    last_summary TEXT,
    created_at   INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS lab_sandboxes (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    name          TEXT    NOT NULL UNIQUE,
    source_stack  TEXT    NOT NULL,
    sandbox_stack TEXT    NOT NULL UNIQUE,
    status        TEXT    NOT NULL DEFAULT 'created' CHECK (status IN ('created', 'verified', 'promoted', 'discarded')),
    notes         TEXT,
    created_by    TEXT,
    created_at    INTEGER NOT NULL
);
