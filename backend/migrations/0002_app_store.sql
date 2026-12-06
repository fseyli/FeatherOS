-- App Store catalogs (CasaOS or Runtipi format) and the apps they provide.

CREATE TABLE store_sources (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    name           TEXT    NOT NULL,
    url            TEXT    NOT NULL UNIQUE,
    -- casaos, runtipi or mixed; detected when the catalog is synced
    format         TEXT,
    app_count      INTEGER NOT NULL DEFAULT 0,
    last_synced_at INTEGER,
    last_error     TEXT,
    created_at     INTEGER NOT NULL
);

-- source_id 0 holds custom templates written by users.
CREATE TABLE store_apps (
    source_id     INTEGER NOT NULL,
    app_id        TEXT    NOT NULL,
    format        TEXT    NOT NULL CHECK (format IN ('casaos', 'runtipi', 'compose')),
    title         TEXT    NOT NULL,
    tagline       TEXT    NOT NULL DEFAULT '',
    description   TEXT    NOT NULL DEFAULT '',
    category      TEXT    NOT NULL DEFAULT 'Other',
    icon          TEXT,
    icon_file     TEXT,
    author        TEXT,
    version       TEXT,
    port          INTEGER,
    scheme        TEXT,
    path          TEXT,
    architectures TEXT    NOT NULL DEFAULT '[]',
    form_fields   TEXT    NOT NULL DEFAULT '[]',
    compose       TEXT    NOT NULL,
    updated_at    INTEGER NOT NULL,
    PRIMARY KEY (source_id, app_id)
);

CREATE INDEX idx_store_apps_title ON store_apps (title COLLATE NOCASE);
