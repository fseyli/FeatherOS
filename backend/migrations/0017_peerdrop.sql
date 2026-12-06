-- PeerDrop: send a file from one of your devices to another through the server.
-- The file waits in <data_dir>/peerdrop/ until the receiving device downloads
-- and acknowledges it (or for 7 days).

CREATE TABLE IF NOT EXISTS peerdrop_transfers (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id       INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    from_device   INTEGER REFERENCES companion_devices(id) ON DELETE SET NULL,
    from_name     TEXT    NOT NULL,
    to_device     INTEGER NOT NULL REFERENCES companion_devices(id) ON DELETE CASCADE,
    file_name     TEXT    NOT NULL,
    size          INTEGER NOT NULL,
    created_at    INTEGER NOT NULL,
    delivered_at  INTEGER
);

CREATE INDEX IF NOT EXISTS peerdrop_to ON peerdrop_transfers (to_device, delivered_at);
