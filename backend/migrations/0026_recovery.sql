-- Evidence is immutable per run, even when a job changes its sources.
ALTER TABLE backup_runs ADD COLUMN repository_id TEXT;
ALTER TABLE backup_runs ADD COLUMN evidence TEXT;
ALTER TABLE backup_runs ADD COLUMN retained INTEGER NOT NULL DEFAULT 0;
ALTER TABLE backup_destinations ADD COLUMN drill_claimed_at INTEGER;
ALTER TABLE backup_destinations ADD COLUMN drill_cursor INTEGER NOT NULL DEFAULT 0;
CREATE INDEX backup_evidence ON backup_runs(repository_id, snapshot_id) WHERE retained=1;
CREATE TABLE sync_deletions (path TEXT PRIMARY KEY);
INSERT OR IGNORE INTO sync_deletions SELECT original_virtual_path FROM file_trash_items
 WHERE original_virtual_path LIKE '/Backups/%';
