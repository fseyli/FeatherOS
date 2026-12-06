-- M7: Non-ZFS storage adapters & LUKS2 data volumes, Files Recycle Bin &
-- expiring/password-protected share links, and App Compose revision history.

CREATE TABLE IF NOT EXISTS storage_volumes (
    id                INTEGER PRIMARY KEY AUTOINCREMENT,
    name              TEXT    NOT NULL UNIQUE,
    adapter           TEXT    NOT NULL CHECK (adapter IN ('btrfs', 'ext4', 'xfs', 'mergerfs', 'luks2')),
    device_or_sources TEXT    NOT NULL,
    mount_point       TEXT    NOT NULL,
    encrypted         INTEGER NOT NULL DEFAULT 0,
    luks_locked       INTEGER NOT NULL DEFAULT 0,
    created_at        INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS file_trash_items (
    id                    INTEGER PRIMARY KEY AUTOINCREMENT,
    trash_name            TEXT    NOT NULL UNIQUE,
    original_virtual_path TEXT    NOT NULL,
    is_dir                INTEGER NOT NULL DEFAULT 0,
    size_bytes            INTEGER NOT NULL DEFAULT 0,
    deleted_by            TEXT,
    deleted_at            INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS file_share_links (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    token          TEXT    NOT NULL UNIQUE,
    virtual_path   TEXT    NOT NULL,
    created_by     TEXT,
    password_hash  TEXT,
    expires_at     INTEGER,
    max_downloads  INTEGER,
    download_count INTEGER NOT NULL DEFAULT 0,
    created_at     INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_file_share_links_token ON file_share_links (token);

CREATE TABLE IF NOT EXISTS stack_revisions (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    stack_name TEXT    NOT NULL,
    compose    TEXT    NOT NULL,
    env_text   TEXT    NOT NULL DEFAULT '',
    note       TEXT,
    created_by TEXT,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_stack_revisions_stack ON stack_revisions (stack_name, id DESC);
