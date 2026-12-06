CREATE TABLE media_libraries (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL CHECK (kind IN ('gallery', 'movies', 'music')),
    owner_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    path TEXT NOT NULL,
    shared INTEGER NOT NULL DEFAULT 0 CHECK (shared IN (0, 1)),
    last_scan INTEGER,
    scan_generation INTEGER NOT NULL DEFAULT 0,
    UNIQUE (kind, owner_id, path)
);

CREATE INDEX media_libraries_access ON media_libraries(kind, owner_id, shared);

CREATE TABLE media_items (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    library_id INTEGER NOT NULL REFERENCES media_libraries(id) ON DELETE CASCADE,
    relative_path TEXT NOT NULL,
    name TEXT NOT NULL,
    media_type TEXT NOT NULL CHECK (media_type IN ('image', 'video', 'audio')),
    size INTEGER NOT NULL,
    modified INTEGER NOT NULL,
    scan_generation INTEGER NOT NULL,
    UNIQUE (library_id, relative_path)
);

CREATE INDEX media_items_modified ON media_items(library_id, modified DESC, id DESC);

CREATE TABLE media_state (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    item_id INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    favorite INTEGER NOT NULL DEFAULT 0 CHECK (favorite IN (0, 1)),
    position REAL NOT NULL DEFAULT 0 CHECK (position >= 0),
    played_at INTEGER,
    PRIMARY KEY (user_id, item_id)
);
