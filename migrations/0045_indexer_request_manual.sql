-- The request log also keeps what the manual search page (`/api/v1/search`) asked and downloaded:
-- source `manual`, without an instance. SQLite cannot change a CHECK in place, so the table is
-- rebuilt with the same columns, ids and indexes.
ALTER TABLE indexer_request RENAME TO indexer_request_old;
DROP INDEX indexer_request_at;
DROP INDEX indexer_request_indexer;
DROP INDEX indexer_request_instance;
DROP INDEX indexer_request_arr;

CREATE TABLE indexer_request (
    id             INTEGER PRIMARY KEY,
    at             INTEGER NOT NULL,
    -- The *arr that asked; NULL for predatarr's own prefetch and for a manual search.
    instance_id    INTEGER REFERENCES instance(id) ON DELETE CASCADE,
    indexer_id     INTEGER NOT NULL REFERENCES indexer(id) ON DELETE CASCADE,
    kind           TEXT    NOT NULL CHECK (kind IN ('caps', 'rss', 'search', 'grab')),
    source         TEXT    NOT NULL CHECK (source IN ('arr', 'prefetch', 'manual')),
    -- The canonical request without any key; NULL for a grab.
    query          TEXT,
    -- A grab's release title.
    title          TEXT,
    origin         TEXT    NOT NULL CHECK (origin IN ('hit', 'miss', 'coalesced', 'stale', 'error')),
    -- A stable code when origin = 'error'.
    error          TEXT,
    ms             INTEGER NOT NULL,
    releases       INTEGER NOT NULL DEFAULT 0,
    filtered       INTEGER NOT NULL DEFAULT 0,
    extras         INTEGER NOT NULL DEFAULT 0,
    arr_request_id INTEGER REFERENCES arr_request(id) ON DELETE SET NULL
) STRICT;

INSERT INTO indexer_request (id, at, instance_id, indexer_id, kind, source, query, title, origin, error, ms,
    releases, filtered, extras, arr_request_id)
SELECT id, at, instance_id, indexer_id, kind, source, query, title, origin, error, ms, releases, filtered, extras,
    arr_request_id
FROM indexer_request_old;
DROP TABLE indexer_request_old;

CREATE INDEX indexer_request_at ON indexer_request(at);
CREATE INDEX indexer_request_indexer ON indexer_request(indexer_id, id);
CREATE INDEX indexer_request_instance ON indexer_request(instance_id, id);
CREATE INDEX indexer_request_arr ON indexer_request(arr_request_id);
