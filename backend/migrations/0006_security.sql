-- Feather OS M3: RBAC (admin/member/viewer), TOTP 2FA, recovery codes,
-- revocable sessions, WebAuthn passkeys, scoped API tokens, and firewall rules.

-- Rebuild users table to expand role CHECK constraint to include 'viewer'
-- and add display_name + TOTP columns while preserving existing rows.
CREATE TABLE users_new (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    username        TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    display_name    TEXT,
    password_hash   TEXT    NOT NULL,
    role            TEXT    NOT NULL DEFAULT 'admin' CHECK (role IN ('admin', 'member', 'viewer')),
    session_version INTEGER NOT NULL DEFAULT 1,
    totp_secret     TEXT,
    totp_enabled    INTEGER NOT NULL DEFAULT 0,
    created_at      INTEGER NOT NULL,
    last_login_at   INTEGER
);

INSERT INTO users_new (id, username, password_hash, role, session_version, created_at, last_login_at)
SELECT id, username, password_hash, role, session_version, created_at, last_login_at FROM users;

DROP TABLE users;
ALTER TABLE users_new RENAME TO users;

CREATE TABLE user_sessions (
    id           TEXT    PRIMARY KEY,
    user_id      INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at   INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL,
    expires_at   INTEGER NOT NULL,
    ip           TEXT,
    user_agent   TEXT,
    revoked      INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX idx_user_sessions_user ON user_sessions (user_id, revoked);

CREATE TABLE recovery_codes (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id   INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    code_hash TEXT    NOT NULL,
    used_at   INTEGER
);
CREATE INDEX idx_recovery_codes_user ON recovery_codes (user_id);

CREATE TABLE api_tokens (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id      INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name         TEXT    NOT NULL,
    prefix       TEXT    NOT NULL,
    token_hash   TEXT    NOT NULL UNIQUE,
    scopes       TEXT    NOT NULL,
    created_at   INTEGER NOT NULL,
    last_used_at INTEGER,
    expires_at   INTEGER,
    revoked      INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX idx_api_tokens_user ON api_tokens (user_id, revoked);

CREATE TABLE passkeys (
    id              TEXT    PRIMARY KEY,
    user_id         INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name            TEXT    NOT NULL,
    credential_id   TEXT    NOT NULL UNIQUE,
    public_key_spki TEXT    NOT NULL,
    sign_count      INTEGER NOT NULL DEFAULT 0,
    created_at      INTEGER NOT NULL,
    last_used_at    INTEGER
);
CREATE INDEX idx_passkeys_user ON passkeys (user_id);

CREATE TABLE firewall_rules (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    port    INTEGER NOT NULL,
    proto   TEXT    NOT NULL CHECK (proto IN ('tcp', 'udp')),
    source  TEXT    NOT NULL DEFAULT 'any',
    action  TEXT    NOT NULL DEFAULT 'accept' CHECK (action IN ('accept', 'drop')),
    comment TEXT    NOT NULL DEFAULT '',
    enabled INTEGER NOT NULL DEFAULT 1
);
