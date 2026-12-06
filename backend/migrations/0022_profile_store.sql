-- Profile pictures (stored as <data_dir>/avatars/<user id>.jpg) and App Store screenshots.
ALTER TABLE users ADD COLUMN avatar_version INTEGER NOT NULL DEFAULT 0;
ALTER TABLE store_apps ADD COLUMN screenshots TEXT NOT NULL DEFAULT '[]';
