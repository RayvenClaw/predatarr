-- The share of files that meet their target, per target and day (docs/specs/compliance-trend.md).
-- `stats_snapshot` holds the same counts per instance; this adds the target the finding was judged
-- by. Counts of ok, violation and missing only: the share is ok / (ok + violation + missing).
CREATE TABLE stats_snapshot_target (
    instance_id INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    target_id   INTEGER NOT NULL REFERENCES target(id) ON DELETE CASCADE,
    -- Unix day: taken_at / 86400.
    day         INTEGER NOT NULL,
    taken_at    INTEGER NOT NULL,
    ok          INTEGER NOT NULL,
    violation   INTEGER NOT NULL,
    missing     INTEGER NOT NULL,
    PRIMARY KEY (instance_id, target_id, day)
) STRICT, WITHOUT ROWID;
CREATE INDEX stats_snapshot_target_target ON stats_snapshot_target(target_id);

-- Which release ran since when: a mark on the trend where a new version took over. One row per
-- change, written when the process starts and finds another version than the newest row.
CREATE TABLE version_seen (
    first_seen_at INTEGER PRIMARY KEY,
    version       TEXT NOT NULL,
    commit_id     TEXT
) STRICT;
