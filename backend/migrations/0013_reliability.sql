ALTER TABLE backup_jobs ADD COLUMN last_started_at INTEGER;
ALTER TABLE backup_runs ADD COLUMN verified_paths TEXT;
ALTER TABLE ha_replications ADD COLUMN last_checked_at INTEGER;
ALTER TABLE ha_replications ADD COLUMN last_seen_at INTEGER;
-- Earlier versions recorded peer probes as synchronizations.
UPDATE ha_replications SET last_checked_at = last_sync_at, last_sync_at = NULL,
    last_status = 'never', last_summary = 'Previous check did not verify a transfer' WHERE last_sync_at IS NOT NULL;
ALTER TABLE jobs ADD COLUMN cancel_requested INTEGER NOT NULL DEFAULT 0;
ALTER TABLE jobs ADD COLUMN stopped INTEGER NOT NULL DEFAULT 0;
ALTER TABLE jobs ADD COLUMN cancellable INTEGER NOT NULL DEFAULT 0;
CREATE TABLE volume_history (
    mount TEXT NOT NULL, device TEXT NOT NULL, hour INTEGER NOT NULL,
    ts INTEGER NOT NULL, capacity INTEGER NOT NULL, free INTEGER NOT NULL,
    PRIMARY KEY (mount,device,hour)
);
CREATE TABLE volume_thresholds (mount TEXT PRIMARY KEY, percent INTEGER NOT NULL CHECK(percent BETWEEN 1 AND 99));
