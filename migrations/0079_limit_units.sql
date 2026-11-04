-- Hourly and rolling 24-hour limits (indexer-proxy spec §8.1). `queries_unit` and `grabs_unit` say
-- what `queries_per_day` and `grabs_per_day` count over: `day` (the UTC calendar day, as before),
-- `rolling` (the last 24 hours) or `hour` (the current UTC hour). `use_reported_limits` lets the
-- limits an indexer reports itself (caps `apimax`/`grabmax`, X-RateLimit headers) apply when they are
-- stricter than the ones set here; off by default.
ALTER TABLE indexer ADD COLUMN queries_unit TEXT NOT NULL DEFAULT 'day' CHECK (queries_unit IN ('day', 'rolling', 'hour'));
ALTER TABLE indexer ADD COLUMN grabs_unit TEXT NOT NULL DEFAULT 'day' CHECK (grabs_unit IN ('day', 'rolling', 'hour'));
ALTER TABLE indexer ADD COLUMN use_reported_limits INTEGER NOT NULL DEFAULT 0 CHECK (use_reported_limits IN (0, 1));

-- What counts against a rolling or hourly limit: queries and grabs per indexer and UTC hour. A window
-- is a primary-key range of at most 24 rows, so the check never scans. Only indexers whose limit
-- is in one of those units write here; kept 48 hours.
CREATE TABLE indexer_take_hour (
    indexer_id INTEGER NOT NULL REFERENCES indexer(id) ON DELETE CASCADE,
    hour       INTEGER NOT NULL,
    queries    INTEGER NOT NULL DEFAULT 0,
    grabs      INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (indexer_id, hour)
) STRICT, WITHOUT ROWID;
