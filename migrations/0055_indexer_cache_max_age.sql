-- A per-indexer maximum age for cached search and RSS answers, in minutes. An answer older than
-- that is not served: the indexer is asked again and its answer is stored. NULL = the usual
-- freshness of each kind.
ALTER TABLE indexer ADD COLUMN cache_max_age_minutes INTEGER
    CHECK (cache_max_age_minutes IS NULL OR cache_max_age_minutes BETWEEN 1 AND 43200);
