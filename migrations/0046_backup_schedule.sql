-- One row: when database snapshots are written into <data dir>/backups and how many are kept
-- (validated JSON, `backup::Schedule`; NULL or no row = the defaults), and what the last one did.
CREATE TABLE backup_schedule (
    id            INTEGER PRIMARY KEY CHECK (id = 1),
    settings_json TEXT,
    -- When the settings were saved: the schedule counts from here.
    updated_at    INTEGER NOT NULL DEFAULT 0,
    last_run_at   INTEGER,
    last_ok_at    INTEGER,
    -- `disk_full` or `failed`; NULL after a snapshot that worked. Details are in the log.
    last_error    TEXT,
    last_bytes    INTEGER
) STRICT;
