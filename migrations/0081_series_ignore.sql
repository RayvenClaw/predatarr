-- Ignore a whole series, future episodes included (SPEC §4.5). The row says what is ignored and
-- until when; the sync copies it onto the episodes it adds (`item_hunt.ignored_until`, flagged
-- `series_ignored`), so status, candidates, rescans and the ignore timer need no second path.
CREATE TABLE series_ignore (
    instance_id   INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    series_arr_id INTEGER NOT NULL,
    -- Unix seconds; `IGNORE_FOREVER` for no end.
    until         INTEGER NOT NULL,
    reason        TEXT,
    created_at    INTEGER NOT NULL,
    PRIMARY KEY (instance_id, series_arr_id)
) STRICT, WITHOUT ROWID;

-- The ignore on this episode came from its series (undone with it); a person's own ignore is not.
ALTER TABLE item_hunt ADD COLUMN series_ignored INTEGER NOT NULL DEFAULT 0;
