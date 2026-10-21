-- Indexer statistics (docs/specs/indexer-proxy.md §8.3): every upstream call predatarr made, as a
-- per-day latency histogram. Percentiles stay cheap and the table stays small (at most a few
-- dozen rows per indexer and day), unlike a log row per call.
CREATE TABLE indexer_call (
    indexer_id INTEGER NOT NULL REFERENCES indexer(id) ON DELETE CASCADE,
    -- UTC day (unix seconds / 86400), as in indexer_usage.
    day        INTEGER NOT NULL,
    kind       TEXT    NOT NULL CHECK (kind IN ('caps', 'rss', 'search', 'grab')),
    -- `ok`, `timeout` or an indexer error code (`indexer_rate_limited`, ...).
    outcome    TEXT    NOT NULL CHECK (length(outcome) BETWEEN 1 AND 40),
    -- Index into the latency bounds of src/indexers/stats.rs.
    bucket     INTEGER NOT NULL CHECK (bucket BETWEEN 0 AND 63),
    calls      INTEGER NOT NULL DEFAULT 0,
    ms_sum     INTEGER NOT NULL DEFAULT 0,
    ms_max     INTEGER NOT NULL DEFAULT 0,
    -- Releases in the answers (rss and search), and how many answers had none.
    results    INTEGER NOT NULL DEFAULT 0,
    empty      INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (indexer_id, day, kind, outcome, bucket)
) STRICT;
CREATE INDEX indexer_call_day ON indexer_call(day);
