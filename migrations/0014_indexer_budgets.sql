-- Indexer budgets, usage, the release-file cache, an outbound proxy and link tags
-- (docs/specs/indexer-proxy.md §8, §5.4, §9.3, §6.3).

-- NULL = unlimited. Usenet indexers cap API hits and NZB grabs per day.
ALTER TABLE indexer ADD COLUMN queries_per_day INTEGER;
ALTER TABLE indexer ADD COLUMN grabs_per_day INTEGER;
ALTER TABLE indexer ADD COLUMN min_interval_ms INTEGER NOT NULL DEFAULT 0;
ALTER TABLE indexer ADD COLUMN max_concurrent INTEGER NOT NULL DEFAULT 2;
-- XChaCha20-Poly1305 under the key file (it may embed credentials); AAD `indexerproxy:<id>`.
ALTER TABLE indexer ADD COLUMN proxy_url_enc BLOB;

-- Tag labels (lowercase letters, digits, hyphens) the synced entry should carry.
ALTER TABLE indexer_link ADD COLUMN tags_json TEXT NOT NULL DEFAULT '[]';

-- One row per indexer and UTC day (day = unix seconds / 86400).
CREATE TABLE indexer_usage (
    indexer_id   INTEGER NOT NULL REFERENCES indexer(id) ON DELETE CASCADE,
    day          INTEGER NOT NULL,
    queries      INTEGER NOT NULL DEFAULT 0,
    cache_hits   INTEGER NOT NULL DEFAULT 0,
    stale_served INTEGER NOT NULL DEFAULT 0,
    grabs        INTEGER NOT NULL DEFAULT 0,
    errors       INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (indexer_id, day)
) STRICT;

-- Downloaded .nzb/.torrent files, kept a few minutes so a retried grab is not a second grab.
CREATE TABLE file_cache (
    key          BLOB    PRIMARY KEY,
    indexer_id   INTEGER NOT NULL REFERENCES indexer(id) ON DELETE CASCADE,
    content_type TEXT    NOT NULL,
    body         BLOB    NOT NULL,
    expires_at   INTEGER NOT NULL
) STRICT;
CREATE INDEX file_cache_expiry ON file_cache(expires_at);
