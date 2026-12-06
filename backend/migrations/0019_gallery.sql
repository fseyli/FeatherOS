-- Feather Gallery: albums, tags, ratings, captions, manual corrections,
-- archive and hidden items, duplicates, trash, edits, motion photos and
-- share links. Additive only.

-- Item attributes shared by everyone who can see the item.
ALTER TABLE media_items ADD COLUMN rating INTEGER CHECK (rating BETWEEN 0 AND 5);
ALTER TABLE media_items ADD COLUMN caption TEXT;
-- Corrections made in Gallery win over what the file says.
ALTER TABLE media_items ADD COLUMN manual_date INTEGER NOT NULL DEFAULT 0 CHECK (manual_date IN (0, 1));
ALTER TABLE media_items ADD COLUMN manual_location INTEGER NOT NULL DEFAULT 0 CHECK (manual_location IN (0, 1));
-- 64-bit difference hash of the preview, for similar-photo detection.
ALTER TABLE media_items ADD COLUMN phash INTEGER;
-- BLAKE3 of the whole file, for exact duplicates.
ALTER TABLE media_items ADD COLUMN content_hash TEXT;
-- Non-destructive edit recipe (JSON); previews show it, originals never change.
ALTER TABLE media_items ADD COLUMN edits TEXT;
-- Motion photos: byte offset of the embedded MP4 inside the JPEG.
ALTER TABLE media_items ADD COLUMN motion_offset INTEGER;
-- Live photos: the image's companion video; the video itself is hidden.
ALTER TABLE media_items ADD COLUMN live_video_id INTEGER REFERENCES media_items(id) ON DELETE SET NULL;
ALTER TABLE media_items ADD COLUMN live_part INTEGER NOT NULL DEFAULT 0 CHECK (live_part IN (0, 1));
-- Moved to the Feather Files recycle bin from Gallery.
ALTER TABLE media_items ADD COLUMN trash_id INTEGER;
ALTER TABLE media_items ADD COLUMN trashed_at INTEGER;

CREATE INDEX media_items_content_hash ON media_items(content_hash);
CREATE INDEX media_items_trash ON media_items(trashed_at);

-- Per-person view state.
ALTER TABLE media_state ADD COLUMN archived INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1));
ALTER TABLE media_state ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0 CHECK (hidden IN (0, 1));

CREATE TABLE media_tags (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE
);

CREATE TABLE media_item_tags (
    item_id INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    tag_id INTEGER NOT NULL REFERENCES media_tags(id) ON DELETE CASCADE,
    PRIMARY KEY (item_id, tag_id)
);

CREATE INDEX media_item_tags_tag ON media_item_tags(tag_id);

CREATE TABLE media_albums (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    cover_item_id INTEGER REFERENCES media_items(id) ON DELETE SET NULL,
    -- NULL for a manual album; JSON rules for a smart album.
    rules TEXT,
    sort TEXT NOT NULL DEFAULT 'taken_desc' CHECK (sort IN ('taken_desc', 'taken_asc', 'added_desc')),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX media_albums_owner ON media_albums(owner_id);

CREATE TABLE media_album_items (
    album_id INTEGER NOT NULL REFERENCES media_albums(id) ON DELETE CASCADE,
    item_id INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    added_by INTEGER REFERENCES users(id) ON DELETE SET NULL,
    added_at INTEGER NOT NULL,
    PRIMARY KEY (album_id, item_id)
);

CREATE INDEX media_album_items_item ON media_album_items(item_id);

CREATE TABLE media_album_members (
    album_id INTEGER NOT NULL REFERENCES media_albums(id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    role TEXT NOT NULL CHECK (role IN ('viewer', 'contributor')),
    PRIMARY KEY (album_id, user_id)
);

CREATE INDEX media_album_members_user ON media_album_members(user_id);

-- Pairs a person marked as "not duplicates".
CREATE TABLE media_duplicate_ignores (
    a INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    b INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    PRIMARY KEY (a, b),
    CHECK (a < b)
);

-- Public links to an album or a selection. Only a SHA-256 of the token is stored.
CREATE TABLE media_shares (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    token_hash TEXT NOT NULL UNIQUE,
    owner_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    album_id INTEGER REFERENCES media_albums(id) ON DELETE CASCADE,
    password_hash TEXT,
    expires_at INTEGER,
    allow_download INTEGER NOT NULL DEFAULT 1 CHECK (allow_download IN (0, 1)),
    strip_location INTEGER NOT NULL DEFAULT 1 CHECK (strip_location IN (0, 1)),
    created_at INTEGER NOT NULL,
    revoked_at INTEGER,
    views INTEGER NOT NULL DEFAULT 0,
    last_viewed_at INTEGER,
    failed_unlocks INTEGER NOT NULL DEFAULT 0,
    locked_until INTEGER
);

-- Items of a selection link (album links follow the album).
CREATE TABLE media_share_items (
    share_id INTEGER NOT NULL REFERENCES media_shares(id) ON DELETE CASCADE,
    item_id INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    PRIMARY KEY (share_id, item_id)
);

-- Short-lived access keys handed out after a share password was entered.
CREATE TABLE media_share_keys (
    key_hash TEXT PRIMARY KEY,
    share_id INTEGER NOT NULL REFERENCES media_shares(id) ON DELETE CASCADE,
    expires_at INTEGER NOT NULL
);
