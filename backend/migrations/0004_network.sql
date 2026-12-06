-- Reverse proxy routes served by Caddy on ports 80/443.

CREATE TABLE proxy_routes (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    domain     TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    upstream   TEXT    NOT NULL,
    -- auto: Let's Encrypt, internal: Caddy's local CA, off: plain HTTP
    tls        TEXT    NOT NULL DEFAULT 'auto' CHECK (tls IN ('auto', 'internal', 'off')),
    enabled    INTEGER NOT NULL DEFAULT 1,
    created_at INTEGER NOT NULL
);
