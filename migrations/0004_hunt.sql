-- Hunting (SPEC §5.2–§5.4): search commands and per-item tracking.

CREATE TABLE hunt (
    id             INTEGER PRIMARY KEY,
    instance_id    INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    -- MoviesSearch, EpisodeSearch, SeasonSearch, RescanMovie, RescanSeries.
    command        TEXT    NOT NULL,
    -- `auto` (the cycle) or `manual` (a user action).
    trigger        TEXT    NOT NULL,
    arr_command_id INTEGER,
    item_ids_json  TEXT    NOT NULL,
    series_arr_id  INTEGER,
    season         INTEGER,
    -- 1 per movie in MoviesSearch, 1 per episode in EpisodeSearch, 1 per SeasonSearch, 0 for rescans.
    search_units   INTEGER NOT NULL,
    -- dispatching → dispatched → completed | failed | aborted;
    -- dispatch_failed (the POST was refused); dispatch_unknown (crashed mid-POST, no match found).
    state          TEXT    NOT NULL,
    created_at     INTEGER NOT NULL,
    dispatched_at  INTEGER,
    finished_at    INTEGER,
    outcome_json   TEXT    NOT NULL DEFAULT '{}'
) STRICT;
CREATE INDEX hunt_instance_created ON hunt(instance_id, created_at);
CREATE INDEX hunt_state ON hunt(state);

ALTER TABLE item_hunt ADD COLUMN hunt_id INTEGER;
ALTER TABLE item_hunt ADD COLUMN dispatched_at INTEGER;
ALTER TABLE item_hunt ADD COLUMN grabbed_at INTEGER;
ALTER TABLE item_hunt ADD COLUMN exhausted_at INTEGER;
ALTER TABLE item_hunt ADD COLUMN last_rescan_at INTEGER;
ALTER TABLE item_hunt ADD COLUMN rescan_requested INTEGER NOT NULL DEFAULT 0;
ALTER TABLE item_hunt ADD COLUMN updated_at INTEGER;
CREATE INDEX item_hunt_state ON item_hunt(state);

-- Set when the finding is `unknown` only because the file has no mediaInfo.
ALTER TABLE finding ADD COLUMN media_info_missing INTEGER NOT NULL DEFAULT 0;

ALTER TABLE checkpoint ADD COLUMN queue_total INTEGER;
ALTER TABLE checkpoint ADD COLUMN queue_checked_at INTEGER;
ALTER TABLE checkpoint ADD COLUMN last_cycle_at INTEGER;
ALTER TABLE checkpoint ADD COLUMN consecutive_failures INTEGER NOT NULL DEFAULT 0;
ALTER TABLE checkpoint ADD COLUMN last_cycle_error TEXT;
