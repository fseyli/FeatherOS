-- Buddy backup: friends whose encrypted restic backups this server hosts.
CREATE TABLE IF NOT EXISTS buddies (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    name         TEXT    NOT NULL,
    secret_hash  TEXT    NOT NULL,
    quota_bytes  INTEGER NOT NULL,
    created_at   INTEGER NOT NULL,
    last_used_at INTEGER
);
