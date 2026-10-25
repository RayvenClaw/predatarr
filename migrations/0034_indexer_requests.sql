-- RSS prefetch and the request log (docs/specs/indexer-proxy.md §7.6, §8.5).

-- Minutes between predatarr's own fetches of the RSS feeds the *arr poll; NULL = off.
ALTER TABLE indexer ADD COLUMN rss_prefetch_minutes INTEGER;

-- The RSS feeds Radarr and Sonarr poll through predatarr, one per indexer and cache key: what the
-- prefetch refreshes. `query` is the canonical request (spec §7.1); it never holds a key.
CREATE TABLE rss_feed (
    indexer_id INTEGER NOT NULL REFERENCES indexer(id) ON DELETE CASCADE,
    key        BLOB    NOT NULL,
    query      TEXT    NOT NULL,
    polled_at  INTEGER NOT NULL,
    PRIMARY KEY (indexer_id, key)
) STRICT, WITHOUT ROWID;

-- One row per request predatarr answered on its Torznab endpoint, and per prefetch it made. A
-- ring: the janitor keeps the newest rows (spec §8.5).
CREATE TABLE indexer_request (
    id          INTEGER PRIMARY KEY,
    at          INTEGER NOT NULL,
    -- The *arr that asked; NULL for predatarr's own prefetch.
    instance_id INTEGER REFERENCES instance(id) ON DELETE CASCADE,
    indexer_id  INTEGER NOT NULL REFERENCES indexer(id) ON DELETE CASCADE,
    kind        TEXT    NOT NULL CHECK (kind IN ('caps', 'rss', 'search', 'grab')),
    source      TEXT    NOT NULL CHECK (source IN ('arr', 'prefetch')),
    -- The canonical request without any key; NULL for a grab.
    query       TEXT,
    -- A grab's release title.
    title       TEXT,
    origin      TEXT    NOT NULL CHECK (origin IN ('hit', 'miss', 'coalesced', 'stale', 'error')),
    -- A stable code when origin = 'error'.
    error       TEXT,
    ms          INTEGER NOT NULL,
    releases    INTEGER NOT NULL DEFAULT 0,
    filtered    INTEGER NOT NULL DEFAULT 0,
    extras      INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX indexer_request_at ON indexer_request(at);
CREATE INDEX indexer_request_indexer ON indexer_request(indexer_id, id);
CREATE INDEX indexer_request_instance ON indexer_request(instance_id, id);
