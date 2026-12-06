-- Wave 4: Companion client device registry & deduplicated SHA-256 delta sync logs.

CREATE TABLE IF NOT EXISTS companion_devices (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id      INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    api_token_id INTEGER NOT NULL REFERENCES api_tokens(id) ON DELETE CASCADE,
    device_name  TEXT    NOT NULL,
    platform     TEXT    NOT NULL CHECK (platform IN ('windows', 'android', 'macos', 'linux')),
    last_seen_at INTEGER,
    last_ip      TEXT,
    created_at   INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS device_sync_runs (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    device_id      TEXT    NOT NULL,
    target_folder  TEXT    NOT NULL,
    files_checked  INTEGER NOT NULL DEFAULT 0,
    files_uploaded INTEGER NOT NULL DEFAULT 0,
    bytes_uploaded INTEGER NOT NULL DEFAULT 0,
    synced_at      INTEGER NOT NULL
);
