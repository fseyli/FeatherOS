-- Automatic ZFS snapshots and network shares.

CREATE TABLE snapshot_schedules (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    dataset    TEXT    NOT NULL,
    frequency  TEXT    NOT NULL CHECK (frequency IN ('hourly', 'daily', 'weekly')),
    keep       INTEGER NOT NULL CHECK (keep BETWEEN 1 AND 1000),
    enabled    INTEGER NOT NULL DEFAULT 1,
    last_run   INTEGER,
    last_error TEXT,
    created_at INTEGER NOT NULL,
    UNIQUE (dataset, frequency)
);

CREATE TABLE shares (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    name        TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    path        TEXT    NOT NULL,
    comment     TEXT    NOT NULL DEFAULT '',
    smb         INTEGER NOT NULL DEFAULT 1,
    nfs         INTEGER NOT NULL DEFAULT 0,
    read_only   INTEGER NOT NULL DEFAULT 0,
    guest       INTEGER NOT NULL DEFAULT 0,
    -- JSON: [{"user": "alex", "write": true}]
    smb_users   TEXT    NOT NULL DEFAULT '[]',
    -- Space-separated NFS clients, e.g. "192.168.1.0/24 10.0.0.5"
    nfs_clients TEXT    NOT NULL DEFAULT '',
    created_at  INTEGER NOT NULL
);
