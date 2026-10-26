-- Cached answers keep their bodies in a table of their own. In `cache_entry` a body (tens of KB,
-- spilling into overflow pages) sat in front of `hits` and `terms`, so the term purge and the cache
-- statistics read every body of the cache to get at those columns, holding the write lock for
-- seconds, and every hit counted rewrote the body. Without it a row is a few dozen bytes.
ALTER TABLE cache_entry RENAME TO cache_entry_old;
DROP INDEX cache_entry_indexer;
DROP INDEX cache_entry_expiry;
DROP INDEX cache_entry_lru;

CREATE TABLE cache_entry (
    key          BLOB    PRIMARY KEY,
    indexer_id   INTEGER NOT NULL REFERENCES indexer(id) ON DELETE CASCADE,
    kind         TEXT    NOT NULL CHECK (kind IN ('caps', 'rss', 'search')),
    -- Length of the body.
    bytes        INTEGER NOT NULL,
    empty        INTEGER NOT NULL DEFAULT 0,
    created_at   INTEGER NOT NULL,
    fresh_until  INTEGER NOT NULL,
    stale_until  INTEGER NOT NULL,
    last_hit_at  INTEGER NOT NULL,
    hits         INTEGER NOT NULL DEFAULT 0,
    -- Space-separated `imdb:123 tmdb:603 tvdb:81189` of the request, for purging by item.
    terms        TEXT    NOT NULL DEFAULT ''
) STRICT;
CREATE INDEX cache_entry_indexer ON cache_entry(indexer_id, kind);
CREATE INDEX cache_entry_expiry ON cache_entry(stale_until);
CREATE INDEX cache_entry_lru ON cache_entry(last_hit_at);

-- Parsed, validated results; never holds an upstream key (release links are encrypted).
CREATE TABLE cache_body (
    key  BLOB PRIMARY KEY REFERENCES cache_entry(key) ON DELETE CASCADE,
    body BLOB NOT NULL
) STRICT;

INSERT INTO cache_entry (key, indexer_id, kind, bytes, empty, created_at, fresh_until, stale_until, last_hit_at,
    hits, terms)
SELECT key, indexer_id, kind, bytes, empty, created_at, fresh_until, stale_until, last_hit_at, hits, terms
FROM cache_entry_old;
INSERT INTO cache_body (key, body) SELECT key, body FROM cache_entry_old;
DROP TABLE cache_entry_old;
