-- Index sync (docs/specs/indexer-proxy.md §6): per-instance sync settings and, per link, what
-- the *arr's entry should look like and what was last pushed.
CREATE TABLE indexer_sync (
    instance_id       INTEGER PRIMARY KEY REFERENCES instance(id) ON DELETE CASCADE,
    -- `off` writes nothing to the *arr; `add_remove` creates and deletes managed entries;
    -- `full` also repairs them.
    level             TEXT    NOT NULL DEFAULT 'off' CHECK (level IN ('off', 'add_remove', 'full')),
    -- The origin the *arr reaches predatarr at (https://predatarr:9797); required to sync.
    proxy_url         TEXT,
    drift_check_hours INTEGER NOT NULL DEFAULT 6,
    purge_before_hunt INTEGER NOT NULL DEFAULT 1,
    last_run_at       INTEGER,
    -- JSON: {created, updated, deleted, failed, error}
    last_result_json  TEXT,
    updated_at        INTEGER NOT NULL
) STRICT;

ALTER TABLE indexer_link ADD COLUMN enable_rss INTEGER NOT NULL DEFAULT 1;
ALTER TABLE indexer_link ADD COLUMN enable_auto INTEGER NOT NULL DEFAULT 1;
ALTER TABLE indexer_link ADD COLUMN enable_interactive INTEGER NOT NULL DEFAULT 1;
ALTER TABLE indexer_link ADD COLUMN min_seeders INTEGER NOT NULL DEFAULT 1;
-- NULL = the indexer's own priority.
ALTER TABLE indexer_link ADD COLUMN priority INTEGER;
ALTER TABLE indexer_link ADD COLUMN arr_indexer_id INTEGER;
-- SHA-256 (hex) of what was last pushed, without secrets; the proxy key's age is part of it.
ALTER TABLE indexer_link ADD COLUMN desired_hash TEXT;
ALTER TABLE indexer_link ADD COLUMN last_synced_at INTEGER;
ALTER TABLE indexer_link ADD COLUMN last_sync_error TEXT;
