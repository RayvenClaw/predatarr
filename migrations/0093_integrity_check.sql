-- The last database integrity check (`PRAGMA quick_check`): one row, replaced by each run.
CREATE TABLE integrity_check (
    id            INTEGER PRIMARY KEY CHECK (id = 1),
    ran_at        INTEGER NOT NULL,
    ok            INTEGER NOT NULL,
    took_ms       INTEGER NOT NULL,
    -- JSON array of at most 10 messages SQLite printed (empty when ok).
    messages_json TEXT    NOT NULL DEFAULT '[]'
) STRICT;
