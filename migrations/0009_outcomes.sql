-- Outcome report (SPEC §7.10): how long findings take to fix, what it costs,
-- and which indexers' grabs fix them. Timestamps are Unix seconds (UTC).

-- One row per stretch during which an item violated its target. Opened by the
-- first evaluation that finds the item violating or missing, closed by the first
-- that finds it ok. Findings are rewritten on every evaluation, so this is the
-- only record of when a finding appeared.
CREATE TABLE item_outcome (
    id          INTEGER PRIMARY KEY,
    item_id     INTEGER NOT NULL REFERENCES item(id) ON DELETE CASCADE,
    instance_id INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    target_id   INTEGER,
    -- Violation kinds while open (bitmask as in `finding`).
    kinds       INTEGER NOT NULL,
    opened_at   INTEGER NOT NULL,
    closed_at   INTEGER,
    -- Searches that covered the item while open (a season search counts once per episode).
    searches    INTEGER NOT NULL DEFAULT 0,
    -- hunt, queue (predatarr's own work); NULL on a closed row means it changed elsewhere.
    fixed_by    TEXT
) STRICT;
CREATE UNIQUE INDEX item_outcome_open ON item_outcome(item_id) WHERE closed_at IS NULL;
CREATE INDEX item_outcome_closed ON item_outcome(closed_at) WHERE closed_at IS NOT NULL;
CREATE INDEX item_outcome_instance ON item_outcome(instance_id, opened_at);

-- A release the *arr grabbed for an item during one of predatarr's hunts, with
-- the indexer it came from (the *arr's history event) and what became of it.
CREATE TABLE grab (
    id          INTEGER PRIMARY KEY,
    instance_id INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    item_id     INTEGER NOT NULL REFERENCES item(id) ON DELETE CASCADE,
    hunt_id     INTEGER,
    indexer     TEXT    NOT NULL,
    grabbed_at  INTEGER NOT NULL,
    -- NULL while pending; then fixed (imported and the item meets its target),
    -- no_fix (imported, still violating), failed (download failed), stalled (never imported).
    result      TEXT,
    finished_at INTEGER
) STRICT;
CREATE INDEX grab_instance ON grab(instance_id, grabbed_at);
CREATE UNIQUE INDEX grab_pending ON grab(item_id) WHERE result IS NULL;
