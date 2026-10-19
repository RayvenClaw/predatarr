-- Download-queue automation (docs/specs/queue-automation.md).
-- Timestamps are Unix seconds (UTC).

-- What predatarr has seen of each *arr queue entry, so "no progress for N
-- hours" and "import-blocked for N hours" survive restarts.
CREATE TABLE queue_seen (
    instance_id      INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    queue_id         INTEGER NOT NULL,
    group_key        TEXT    NOT NULL,
    title            TEXT    NOT NULL,
    status           TEXT    NOT NULL,
    first_seen_at    INTEGER NOT NULL,
    last_seen_at     INTEGER NOT NULL,
    last_progress_at INTEGER NOT NULL,
    sizeleft         INTEGER,
    -- When the entry started waiting for an import; NULL otherwise.
    blocked_since    INTEGER,
    -- healthy, failed, stalled, import_wait.
    class            TEXT    NOT NULL,
    -- Why predatarr did or did not act (a verdict block code), if it looked.
    note             TEXT,
    PRIMARY KEY (instance_id, queue_id)
) STRICT;

-- Imports and removals, proposed to the user or run automatically. One row
-- per download (a Sonarr season pack is many queue entries, one download).
CREATE TABLE queue_action (
    id            INTEGER PRIMARY KEY,
    instance_id   INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    group_key     TEXT    NOT NULL,
    queue_ids_json TEXT   NOT NULL,
    title         TEXT    NOT NULL,
    action        TEXT    NOT NULL CHECK (action IN ('import', 'remove')),
    -- better_download (import); failed, stalled, unimportable (remove).
    reason        TEXT    NOT NULL,
    item_ids_json TEXT    NOT NULL DEFAULT '[]',
    -- Evidence shown to the user: the *arr's status, the verdict, current vs download.
    detail_json   TEXT    NOT NULL DEFAULT '{}',
    -- proposed → approved → executing → done | failed;
    -- dismissed (the user said no) and expired (no longer true) end it too.
    state         TEXT    NOT NULL CHECK (state IN
                    ('proposed', 'approved', 'executing', 'done', 'failed', 'dismissed', 'expired')),
    -- auto (predatarr decided) or manual (a user approved it).
    trigger       TEXT    NOT NULL CHECK (trigger IN ('auto', 'manual')),
    error         TEXT,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL,
    finished_at   INTEGER
) STRICT;
CREATE INDEX queue_action_instance ON queue_action(instance_id, id);
-- One open action per download and kind.
CREATE UNIQUE INDEX queue_action_open ON queue_action(instance_id, group_key, action)
    WHERE state IN ('proposed', 'approved', 'executing');
