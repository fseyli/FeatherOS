-- One durable retry slot per catalog. The index and active generation switch together.
ALTER TABLE store_sources ADD COLUMN generation TEXT NOT NULL DEFAULT '';
ALTER TABLE store_sources ADD COLUMN retry_at INTEGER;
ALTER TABLE store_sources ADD COLUMN failures INTEGER NOT NULL DEFAULT 0;
UPDATE store_sources SET retry_at=0 WHERE last_error IS NOT NULL OR last_synced_at IS NULL;
CREATE INDEX store_due ON store_sources(retry_at) WHERE retry_at IS NOT NULL;
CREATE INDEX backup_last ON backup_runs(destination_id, kind, finished_at DESC);
