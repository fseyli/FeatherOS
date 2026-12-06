-- Feather Music: artist and album records from tags, play history,
-- playlists (manual and rule-based), internet radio, per-person ratings and
-- app passwords for Subsonic-compatible players. Additive only.

CREATE TABLE music_artists (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE
);

CREATE TABLE music_albums (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    artist_id INTEGER NOT NULL REFERENCES music_artists(id) ON DELETE CASCADE,
    name TEXT NOT NULL COLLATE NOCASE,
    UNIQUE (artist_id, name)
);

ALTER TABLE media_audio ADD COLUMN artist_id INTEGER REFERENCES music_artists(id) ON DELETE SET NULL;
ALTER TABLE media_audio ADD COLUMN album_id INTEGER REFERENCES music_albums(id) ON DELETE SET NULL;
CREATE INDEX media_audio_artist_id ON media_audio(artist_id);
CREATE INDEX media_audio_album_id ON media_audio(album_id);

-- Read every track again so artists and albums get their records.
UPDATE media_items SET state = 0 WHERE media_type = 'audio';

ALTER TABLE media_state ADD COLUMN rating INTEGER CHECK (rating BETWEEN 0 AND 5);

CREATE TABLE music_plays (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    item_id INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    played_at INTEGER NOT NULL,
    -- How long it was listened to, in seconds.
    seconds REAL NOT NULL DEFAULT 0
);

CREATE INDEX music_plays_user ON music_plays(user_id, played_at DESC);
CREATE INDEX music_plays_item ON music_plays(item_id);

CREATE TABLE music_playlists (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    -- NULL for a normal playlist; JSON rules for a smart playlist.
    rules TEXT,
    -- Visible to everyone signed in to this server.
    shared INTEGER NOT NULL DEFAULT 0 CHECK (shared IN (0, 1)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE music_playlist_items (
    playlist_id INTEGER NOT NULL REFERENCES music_playlists(id) ON DELETE CASCADE,
    item_id INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    position INTEGER NOT NULL
);

CREATE INDEX music_playlist_items_order ON music_playlist_items(playlist_id, position);

CREATE TABLE music_radio (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    stream_url TEXT NOT NULL,
    homepage TEXT,
    created_at INTEGER NOT NULL
);

-- App passwords for Subsonic-compatible players. The Subsonic token scheme
-- (md5(password + salt)) needs the password itself, so these are random
-- per-app secrets, stored encrypted with the server key, that only grant
-- music access and are never the account password.
CREATE TABLE music_app_passwords (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    secret TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    last_used_at INTEGER
);

CREATE INDEX music_app_passwords_user ON music_app_passwords(user_id);
