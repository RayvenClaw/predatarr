-- History charts: finding counts per instance per UTC day. Findings only
-- exist as their current state, so the trend is recorded as it happens; the
-- last snapshot of a day wins. Hunts and queue actions are charted from their
-- own tables.
CREATE TABLE stats_snapshot (
    instance_id INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    -- Unix day: taken_at / 86400.
    day         INTEGER NOT NULL,
    taken_at    INTEGER NOT NULL,
    total       INTEGER NOT NULL,
    violation   INTEGER NOT NULL,
    missing     INTEGER NOT NULL,
    unknown     INTEGER NOT NULL,
    ok          INTEGER NOT NULL,
    ignored     INTEGER NOT NULL,
    excluded    INTEGER NOT NULL,
    -- Actionable (violation or missing) items per kind; an item can count in several.
    audio       INTEGER NOT NULL,
    subtitle    INTEGER NOT NULL,
    quality     INTEGER NOT NULL,
    blocked     INTEGER NOT NULL,
    PRIMARY KEY (instance_id, day)
) STRICT, WITHOUT ROWID;

CREATE INDEX hunt_created ON hunt(created_at);
CREATE INDEX queue_action_finished ON queue_action(finished_at);
