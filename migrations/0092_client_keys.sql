-- Keys for tools that are not Radarr or Sonarr (indexer-proxy spec §5.11).
CREATE TABLE client_key (
    id                  INTEGER PRIMARY KEY,
    name                TEXT    NOT NULL UNIQUE CHECK (length(name) BETWEEN 1 AND 64),
    -- XChaCha20-Poly1305 under the key file, AAD `clientkey:<id>`.
    key_enc             BLOB    NOT NULL,
    enabled             INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    -- JSON arrays; empty = every enabled indexer / every category.
    indexer_ids         TEXT    NOT NULL DEFAULT '[]',
    categories          TEXT    NOT NULL DEFAULT '[]',
    min_seeders         INTEGER NOT NULL DEFAULT 0 CHECK (min_seeders BETWEEN 0 AND 1000),
    requests_per_minute INTEGER NOT NULL DEFAULT 60 CHECK (requests_per_minute BETWEEN 1 AND 600),
    grabs_per_day       INTEGER CHECK (grabs_per_day IS NULL OR grabs_per_day BETWEEN 1 AND 1000000),
    created_at          INTEGER NOT NULL,
    rotated_at          INTEGER,
    last_used_at        INTEGER
) STRICT;

-- Release files a client took, per UTC day (the day's limit).
CREATE TABLE client_usage (
    client_id INTEGER NOT NULL REFERENCES client_key(id) ON DELETE CASCADE,
    day       INTEGER NOT NULL,
    grabs     INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (client_id, day)
) STRICT, WITHOUT ROWID;

-- The request log learns the source `client` and which client asked. The table is rebuilt: SQLite
-- cannot widen a CHECK in place.
ALTER TABLE indexer_request RENAME TO indexer_request_old;
DROP INDEX indexer_request_at;
DROP INDEX indexer_request_indexer;
DROP INDEX indexer_request_instance;
DROP INDEX indexer_request_arr;

CREATE TABLE indexer_request (
    id             INTEGER PRIMARY KEY,
    at             INTEGER NOT NULL,
    instance_id    INTEGER REFERENCES instance(id) ON DELETE CASCADE,
    indexer_id     INTEGER NOT NULL REFERENCES indexer(id) ON DELETE CASCADE,
    kind           TEXT    NOT NULL CHECK (kind IN ('caps', 'rss', 'search', 'grab')),
    source         TEXT    NOT NULL CHECK (source IN ('arr', 'prefetch', 'manual', 'client')),
    query          TEXT,
    title          TEXT,
    origin         TEXT    NOT NULL CHECK (origin IN ('hit', 'miss', 'coalesced', 'stale', 'error')),
    error          TEXT,
    ms             INTEGER NOT NULL,
    releases       INTEGER NOT NULL DEFAULT 0,
    filtered       INTEGER NOT NULL DEFAULT 0,
    extras         INTEGER NOT NULL DEFAULT 0,
    arr_request_id INTEGER REFERENCES arr_request(id) ON DELETE SET NULL,
    -- The tool that asked, for source `client`; the row stays when the key is deleted.
    client_id      INTEGER REFERENCES client_key(id) ON DELETE SET NULL
) STRICT;

INSERT INTO indexer_request (id, at, instance_id, indexer_id, kind, source, query, title, origin, error, ms,
    releases, filtered, extras, arr_request_id)
SELECT id, at, instance_id, indexer_id, kind, source, query, title, origin, error, ms, releases, filtered,
    extras, arr_request_id
FROM indexer_request_old;
DROP TABLE indexer_request_old;

CREATE INDEX indexer_request_at ON indexer_request(at);
CREATE INDEX indexer_request_indexer ON indexer_request(indexer_id, id);
CREATE INDEX indexer_request_instance ON indexer_request(instance_id, id);
CREATE INDEX indexer_request_arr ON indexer_request(arr_request_id);
CREATE INDEX indexer_request_client ON indexer_request(client_id, id) WHERE client_id IS NOT NULL;
