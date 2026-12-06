-- M8: Virtual machines, Feather Flow automation rules, Feather Mesh peer pairing,
-- and declarative Feather Blueprints.

CREATE TABLE IF NOT EXISTS vms (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    name       TEXT    NOT NULL UNIQUE,
    os_label   TEXT    NOT NULL,
    vcpus      INTEGER NOT NULL,
    memory_mb  INTEGER NOT NULL,
    disk_gb    INTEGER NOT NULL,
    disk_path  TEXT    NOT NULL,
    iso_path   TEXT,
    firmware   TEXT    NOT NULL DEFAULT 'uefi',
    gpu_pci    TEXT,
    state      TEXT    NOT NULL DEFAULT 'stopped',
    created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS flow_rules (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    name           TEXT    NOT NULL UNIQUE,
    trigger_kind   TEXT    NOT NULL CHECK (trigger_kind IN ('schedule', 'event', 'threshold', 'webhook')),
    trigger_config TEXT    NOT NULL DEFAULT '{}',
    action_kind    TEXT    NOT NULL CHECK (action_kind IN ('doctor_diagnose', 'event_log', 'webhook_post', 'backup_trigger', 'prune_metrics')),
    action_config  TEXT    NOT NULL DEFAULT '{}',
    enabled        INTEGER NOT NULL DEFAULT 1,
    last_run_at    INTEGER,
    last_status    TEXT    NOT NULL DEFAULT 'never',
    last_output    TEXT,
    created_at     INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS mesh_peers (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    name         TEXT    NOT NULL UNIQUE,
    address      TEXT    NOT NULL,
    fingerprint  TEXT    NOT NULL,
    role         TEXT    NOT NULL DEFAULT 'peer' CHECK (role IN ('peer', 'backup_target', 'replica')),
    api_token    TEXT,
    status       TEXT    NOT NULL DEFAULT 'paired',
    last_seen_at INTEGER,
    last_version TEXT,
    created_at   INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS blueprints (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    name           TEXT    NOT NULL,
    description    TEXT,
    blueprint_json TEXT    NOT NULL,
    created_by     TEXT,
    created_at     INTEGER NOT NULL
);
