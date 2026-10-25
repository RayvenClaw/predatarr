-- Release filter counters (docs/specs/release-filter.md §7), per instance and UTC day
-- (day = unix seconds / 86400). In `log` mode `removed` and the rule columns count what would have
-- been removed.
CREATE TABLE filter_day (
    instance_id            INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    day                    INTEGER NOT NULL,
    judged                 INTEGER NOT NULL DEFAULT 0,
    removed                INTEGER NOT NULL DEFAULT 0,
    kept_unknown           INTEGER NOT NULL DEFAULT 0,
    kept_guard             INTEGER NOT NULL DEFAULT 0,
    quality_not_allowed    INTEGER NOT NULL DEFAULT 0,
    below_min_format_score INTEGER NOT NULL DEFAULT 0,
    not_an_upgrade         INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (instance_id, day)
) STRICT;
