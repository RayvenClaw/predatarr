-- One row: the cache settings. `max_age_secs` NULL = no limit beyond each kind's own freshness
-- (indexer-proxy spec §7.2); otherwise no cached answer is kept or served past that age.
CREATE TABLE cache_settings (
    id           INTEGER PRIMARY KEY CHECK (id = 1),
    max_age_secs INTEGER CHECK (max_age_secs IS NULL OR max_age_secs > 0)
) STRICT;
