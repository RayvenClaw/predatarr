-- Hourly indexer statistics (docs/specs/indexer-proxy.md §8.3): the same call histogram as
-- indexer_call, one row set per UTC hour, and the cache counters of indexer_usage per hour. Kept
-- 31 days: the hourly view reaches back a week, and the limit estimates look at 30 days.
CREATE TABLE indexer_call_hour (
    indexer_id INTEGER NOT NULL REFERENCES indexer(id) ON DELETE CASCADE,
    -- Unix hour: unix seconds / 3600.
    hour       INTEGER NOT NULL,
    kind       TEXT    NOT NULL CHECK (kind IN ('caps', 'rss', 'search', 'grab')),
    outcome    TEXT    NOT NULL CHECK (length(outcome) BETWEEN 1 AND 40),
    bucket     INTEGER NOT NULL CHECK (bucket BETWEEN 0 AND 63),
    calls      INTEGER NOT NULL DEFAULT 0,
    ms_sum     INTEGER NOT NULL DEFAULT 0,
    ms_max     INTEGER NOT NULL DEFAULT 0,
    results    INTEGER NOT NULL DEFAULT 0,
    empty      INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (indexer_id, hour, kind, outcome, bucket)
) STRICT, WITHOUT ROWID;
CREATE INDEX indexer_call_hour_hour ON indexer_call_hour(hour);

-- Queries and grabs per hour are the calls above; only what never reaches the indexer is here.
CREATE TABLE indexer_usage_hour (
    indexer_id   INTEGER NOT NULL REFERENCES indexer(id) ON DELETE CASCADE,
    hour         INTEGER NOT NULL,
    cache_hits   INTEGER NOT NULL DEFAULT 0,
    stale_served INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (indexer_id, hour)
) STRICT, WITHOUT ROWID;
CREATE INDEX indexer_usage_hour_hour ON indexer_usage_hour(hour);
