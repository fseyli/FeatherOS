-- Insights: nightly folder sizes (what is growing), internet watchdog checks,
-- share-link receipts and irreplaceable-data marks.

CREATE TABLE IF NOT EXISTS folder_sizes (
    day     INTEGER NOT NULL,          -- unix day (ts / 86400)
    folder  TEXT    NOT NULL,          -- virtual path, e.g. /Backups/pixel-9/Camera
    bytes   INTEGER NOT NULL,
    files   INTEGER NOT NULL,
    PRIMARY KEY (day, folder)
);

CREATE TABLE IF NOT EXISTS internet_checks (
    ts        INTEGER PRIMARY KEY,
    ok        INTEGER NOT NULL,        -- 1 = reached the internet
    latency_ms INTEGER,                -- best of the probes
    dns_ok    INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE IF NOT EXISTS speed_tests (
    ts        INTEGER PRIMARY KEY,
    down_mbps REAL,
    up_mbps   REAL,
    server    TEXT,
    error     TEXT
);

CREATE TABLE IF NOT EXISTS share_receipts (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    token_hash TEXT   NOT NULL,        -- which share link (hash, never the token)
    share_kind TEXT   NOT NULL,        -- files | gallery
    ts        INTEGER NOT NULL,
    ip        TEXT,
    agent     TEXT,
    action    TEXT    NOT NULL         -- open | download
);
CREATE INDEX IF NOT EXISTS idx_share_receipts ON share_receipts (token_hash, ts DESC);

CREATE TABLE IF NOT EXISTS protection_marks (
    path      TEXT PRIMARY KEY,        -- virtual folder path
    class     TEXT NOT NULL            -- irreplaceable | replaceable
);

-- Approve on your phone: sign-ins and admin actions confirmed on a paired phone.
CREATE TABLE IF NOT EXISTS approval_requests (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id     INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind        TEXT    NOT NULL,      -- login | admin
    summary     TEXT    NOT NULL,      -- what is being approved
    ip          TEXT,
    agent       TEXT,
    code        INTEGER NOT NULL,      -- number shown on the computer
    nonce       TEXT    NOT NULL,      -- secret the waiting browser holds
    created_at  INTEGER NOT NULL,
    expires_at  INTEGER NOT NULL,
    status      TEXT    NOT NULL DEFAULT 'pending',  -- pending | approved | denied
    decided_at  INTEGER,
    device_id   INTEGER,
    consumed    INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_approval_user ON approval_requests (user_id, status, expires_at);
