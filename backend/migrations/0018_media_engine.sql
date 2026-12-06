-- Media engine: per-item processing state, photo/video metadata, music tags,
-- video stream details and full-text search. Additive only: existing rows get
-- state 0 (pending) so the background worker fills them in after upgrade.

ALTER TABLE media_items ADD COLUMN state INTEGER NOT NULL DEFAULT 0 CHECK (state IN (0, 1, 2));
ALTER TABLE media_items ADD COLUMN error TEXT;
ALTER TABLE media_items ADD COLUMN attempts INTEGER NOT NULL DEFAULT 0;
ALTER TABLE media_items ADD COLUMN fingerprint TEXT;
ALTER TABLE media_items ADD COLUMN thumb_version INTEGER NOT NULL DEFAULT 0;
ALTER TABLE media_items ADD COLUMN added_at INTEGER;
-- Capture time as the photographer's wall clock, stored as if it were UTC.
ALTER TABLE media_items ADD COLUMN taken_at INTEGER;
ALTER TABLE media_items ADD COLUMN date_source TEXT CHECK (date_source IN ('exif', 'file'));
ALTER TABLE media_items ADD COLUMN width INTEGER;
ALTER TABLE media_items ADD COLUMN height INTEGER;
ALTER TABLE media_items ADD COLUMN duration REAL;
ALTER TABLE media_items ADD COLUMN camera_make TEXT;
ALTER TABLE media_items ADD COLUMN camera_model TEXT;
ALTER TABLE media_items ADD COLUMN lens TEXT;
ALTER TABLE media_items ADD COLUMN iso INTEGER;
ALTER TABLE media_items ADD COLUMN f_number REAL;
ALTER TABLE media_items ADD COLUMN exposure TEXT;
ALTER TABLE media_items ADD COLUMN focal_length REAL;
ALTER TABLE media_items ADD COLUMN lat REAL;
ALTER TABLE media_items ADD COLUMN lon REAL;
ALTER TABLE media_items ADD COLUMN place TEXT;
ALTER TABLE media_items ADD COLUMN country TEXT;

UPDATE media_items SET added_at = modified WHERE added_at IS NULL;

CREATE INDEX media_items_pending ON media_items(state, id DESC);
CREATE INDEX media_items_taken ON media_items(library_id, taken_at DESC, id DESC);
CREATE INDEX media_items_fingerprint ON media_items(library_id, fingerprint);

CREATE TABLE media_audio (
    item_id INTEGER PRIMARY KEY REFERENCES media_items(id) ON DELETE CASCADE,
    title TEXT,
    artist TEXT,
    album_artist TEXT,
    album TEXT,
    track_no INTEGER,
    disc_no INTEGER,
    year INTEGER,
    genre TEXT,
    bitrate INTEGER,
    sample_rate INTEGER,
    bit_depth INTEGER,
    channels INTEGER,
    rg_track_gain REAL,
    rg_album_gain REAL,
    has_cover INTEGER NOT NULL DEFAULT 0,
    lyrics TEXT
);

CREATE INDEX media_audio_album ON media_audio(album_artist, album, disc_no, track_no);
CREATE INDEX media_audio_artist ON media_audio(artist);

CREATE TABLE media_video (
    item_id INTEGER PRIMARY KEY REFERENCES media_items(id) ON DELETE CASCADE,
    container TEXT,
    video_codec TEXT,
    audio_codec TEXT,
    pix_fmt TEXT,
    hdr INTEGER NOT NULL DEFAULT 0,
    bitrate INTEGER,
    -- JSON arrays of {index, codec, language, title, default, channels}.
    audio_tracks TEXT NOT NULL DEFAULT '[]',
    subtitle_tracks TEXT NOT NULL DEFAULT '[]',
    chapters TEXT NOT NULL DEFAULT '[]'
);

CREATE VIRTUAL TABLE media_search USING fts5(
    name, title, people, place, camera,
    tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TRIGGER media_items_search_delete AFTER DELETE ON media_items BEGIN
    DELETE FROM media_search WHERE rowid = old.id;
END;
