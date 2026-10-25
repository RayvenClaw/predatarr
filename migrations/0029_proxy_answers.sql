-- Smart indexing statistics (docs/specs/indexer-proxy.md §8.4): every answer predatarr gave a
-- Radarr or Sonarr on its Torznab endpoint, per UTC hour, as a latency histogram like
-- indexer_call. The time is predatarr's own, from the request arriving to the answer leaving.
CREATE TABLE proxy_answer (
    -- Unix hour: unix seconds / 3600.
    hour        INTEGER NOT NULL,
    instance_id INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    indexer_id  INTEGER NOT NULL REFERENCES indexer(id) ON DELETE CASCADE,
    kind        TEXT    NOT NULL CHECK (kind IN ('caps', 'rss', 'search')),
    -- Where the answer came from: the cache, the indexer, a shared in-flight call, an older copy
    -- because the indexer failed, or an error.
    origin      TEXT    NOT NULL CHECK (origin IN ('hit', 'miss', 'coalesced', 'stale', 'error')),
    -- Index into the latency bounds of src/indexers/stats.rs.
    bucket      INTEGER NOT NULL CHECK (bucket BETWEEN 0 AND 63),
    answers     INTEGER NOT NULL DEFAULT 0,
    ms_sum      INTEGER NOT NULL DEFAULT 0,
    ms_max      INTEGER NOT NULL DEFAULT 0,
    -- Releases sent back, removed by the release filter, and extra title searches made.
    releases    INTEGER NOT NULL DEFAULT 0,
    filtered    INTEGER NOT NULL DEFAULT 0,
    extras      INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (hour, instance_id, indexer_id, kind, origin, bucket)
) STRICT, WITHOUT ROWID;
CREATE INDEX proxy_answer_instance ON proxy_answer(instance_id);
CREATE INDEX proxy_answer_indexer ON proxy_answer(indexer_id);
