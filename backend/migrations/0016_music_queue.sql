CREATE TABLE music_queues (
    user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    item_ids TEXT NOT NULL,
    current_id INTEGER REFERENCES media_items(id) ON DELETE SET NULL
);
