-- The *arr's own health checks (docs/specs/arr-health.md), as last read: kept so the list survives
-- a restart and the AI API can read it. predatarr writes nothing to the *arr for this.
CREATE TABLE arr_health (
    instance_id INTEGER PRIMARY KEY REFERENCES instance(id) ON DELETE CASCADE,
    -- The validated list: [{source, type, message, wiki_url}].
    items_json  TEXT    NOT NULL DEFAULT '[]',
    fetched_at  INTEGER,
    last_error  TEXT,
    -- When the list last differed from the one before.
    changed_at  INTEGER
) STRICT;
