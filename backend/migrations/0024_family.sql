-- Share receipts by share id (replaces the token-hash version from 0023, which was never filled).
DROP INDEX IF EXISTS idx_share_receipts;
DROP TABLE IF EXISTS share_receipts;
CREATE TABLE share_receipts (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    share_kind TEXT    NOT NULL,      -- files | gallery
    share_id   INTEGER NOT NULL,      -- file_share_links.id or media_shares.id
    ts         INTEGER NOT NULL,
    ip         TEXT,
    agent      TEXT,
    action     TEXT    NOT NULL       -- open | download
);
CREATE INDEX idx_share_receipts ON share_receipts (share_kind, share_id, ts DESC);

-- Lost-phone panel, shared clipboard and handoff.
ALTER TABLE companion_devices ADD COLUMN lost_at INTEGER;
ALTER TABLE companion_devices ADD COLUMN wiped_at INTEGER;

CREATE TABLE IF NOT EXISTS clipboard_items (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id     INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    from_device TEXT    NOT NULL,      -- device name, or "Web"
    kind        TEXT    NOT NULL,      -- text | link | image
    content     TEXT    NOT NULL,      -- text, or base64 PNG/JPEG for images (<= 4 MB)
    created_at  INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_clipboard_user ON clipboard_items (user_id, created_at DESC);

CREATE TABLE IF NOT EXISTS handoffs (
    user_id     INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    from_device TEXT    NOT NULL,
    kind        TEXT    NOT NULL,      -- music | movie | file
    payload     TEXT    NOT NULL,      -- JSON: ids, queue, position
    created_at  INTEGER NOT NULL
);

-- Legacy access: trusted people get read-only access to chosen folders if the
-- owner stops signing in for a long time (after a warning they can cancel).
CREATE TABLE IF NOT EXISTS legacy_plans (
    user_id     INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    days        INTEGER NOT NULL DEFAULT 90,
    folders     TEXT    NOT NULL DEFAULT '[]',   -- virtual folder paths
    state       TEXT    NOT NULL DEFAULT 'off',  -- off | armed | warned | released
    warned_at   INTEGER,
    released_at INTEGER,
    updated_at  INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS legacy_contacts (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id     INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name        TEXT    NOT NULL,
    code_hash   TEXT    NOT NULL,
    created_at  INTEGER NOT NULL,
    last_opened_at INTEGER
);
