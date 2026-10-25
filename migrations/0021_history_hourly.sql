-- Hourly History charts: the same finding counts as stats_snapshot, one row per
-- instance per UTC hour; the last snapshot of an hour wins. Kept for a fortnight,
-- as the hourly view reaches back a week.
CREATE TABLE stats_snapshot_hour (
    instance_id INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    -- Unix hour: taken_at / 3600.
    hour        INTEGER NOT NULL,
    taken_at    INTEGER NOT NULL,
    total       INTEGER NOT NULL,
    violation   INTEGER NOT NULL,
    missing     INTEGER NOT NULL,
    unknown     INTEGER NOT NULL,
    ok          INTEGER NOT NULL,
    ignored     INTEGER NOT NULL,
    excluded    INTEGER NOT NULL,
    audio       INTEGER NOT NULL,
    subtitle    INTEGER NOT NULL,
    quality     INTEGER NOT NULL,
    blocked     INTEGER NOT NULL,
    PRIMARY KEY (instance_id, hour)
) STRICT, WITHOUT ROWID;
