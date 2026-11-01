-- How the last write of predatarr's delay profile went (docs/specs/arr-delay-profiles.md §5). The
-- automatic write runs after a sync with nobody watching, so its failure has to be kept to be seen.
-- Timestamps are Unix seconds (UTC).
CREATE TABLE arr_delay (
    instance_id     INTEGER PRIMARY KEY REFERENCES instance(id) ON DELETE CASCADE,
    last_applied_at INTEGER,
    last_error      TEXT,
    updated_at      INTEGER NOT NULL
) STRICT;
