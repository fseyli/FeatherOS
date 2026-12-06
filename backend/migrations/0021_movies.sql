-- Feather Movies: movies and TV shows read from file names, folders and
-- Kodi/Jellyfin-style .nfo files (no online services), watched state,
-- collections, parental age limits, trickplay previews and intro/credits
-- markers. Additive only.

CREATE TABLE video_shows (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    library_id INTEGER NOT NULL REFERENCES media_libraries(id) ON DELETE CASCADE,
    -- Folder of the show relative to the library ('' when episodes sit at the top).
    folder TEXT NOT NULL,
    title TEXT NOT NULL,
    year INTEGER,
    plot TEXT,
    genres TEXT NOT NULL DEFAULT '[]',
    content_rating TEXT,
    -- Artwork files relative to the library.
    poster TEXT,
    backdrop TEXT,
    UNIQUE (library_id, folder)
);

CREATE TABLE video_meta (
    item_id INTEGER PRIMARY KEY REFERENCES media_items(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('movie', 'episode')),
    title TEXT NOT NULL,
    sort_title TEXT NOT NULL,
    year INTEGER,
    plot TEXT,
    tagline TEXT,
    genres TEXT NOT NULL DEFAULT '[]',
    content_rating TEXT,
    -- Minimum viewer age derived from content_rating; NULL when unknown.
    min_age INTEGER,
    director TEXT,
    cast_names TEXT NOT NULL DEFAULT '[]',
    studio TEXT,
    collection TEXT,
    show_id INTEGER REFERENCES video_shows(id) ON DELETE SET NULL,
    season INTEGER,
    episode INTEGER,
    episode_end INTEGER,
    poster TEXT,
    backdrop TEXT,
    intro_start REAL,
    intro_end REAL,
    credits_start REAL,
    -- 0 not analysed, 1 analysed (with or without a result).
    intro_checked INTEGER NOT NULL DEFAULT 0,
    -- Trickplay sprite version (0 none).
    trickplay INTEGER NOT NULL DEFAULT 0,
    trickplay_interval REAL
);

CREATE INDEX video_meta_show ON video_meta(show_id, season, episode);
CREATE INDEX video_meta_kind ON video_meta(kind, sort_title);
CREATE INDEX video_meta_collection ON video_meta(collection);

-- Chromaprint fingerprints of the first minutes of episodes, for intro detection.
CREATE TABLE video_fingerprints (
    item_id INTEGER PRIMARY KEY REFERENCES media_items(id) ON DELETE CASCADE,
    seconds REAL NOT NULL,
    data BLOB NOT NULL
);

ALTER TABLE media_state ADD COLUMN completed INTEGER NOT NULL DEFAULT 0 CHECK (completed IN (0, 1));
ALTER TABLE media_state ADD COLUMN completed_at INTEGER;

-- Read every video in Movies libraries again for titles, shows and artwork.
UPDATE media_items SET state = 0 WHERE media_type = 'video' AND library_id IN (SELECT id FROM media_libraries WHERE kind = 'movies');
