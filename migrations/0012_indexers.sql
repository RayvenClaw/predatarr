-- Indexer proxy (docs/specs/indexer-proxy.md): upstream Newznab/Torznab indexers, which *arr
-- instances may use them, the key each instance presents, and the query cache.
-- Timestamps are Unix seconds (UTC).
CREATE TABLE indexer (
    id             INTEGER PRIMARY KEY,
    name           TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    protocol       TEXT    NOT NULL CHECK (protocol IN ('usenet', 'torrent')),
    base_url       TEXT    NOT NULL,
    api_path       TEXT    NOT NULL DEFAULT '/api',
    -- XChaCha20-Poly1305 under the key file; AAD `indexer:<id>:api_key`.
    api_key_enc    BLOB    NOT NULL,
    allow_http     INTEGER NOT NULL DEFAULT 0,
    enabled        INTEGER NOT NULL DEFAULT 1,
    priority       INTEGER NOT NULL DEFAULT 25,
    timeout_s      INTEGER NOT NULL DEFAULT 20,
    -- The upstream's capabilities as last fetched (JSON), for the GUI and the caps answer.
    caps_json      TEXT,
    caps_fetched_at INTEGER,
    -- Health (spec §8.2): `ok`, `degraded` (backing off) or `disabled` (credentials refused).
    state          TEXT    NOT NULL DEFAULT 'ok' CHECK (state IN ('ok', 'degraded', 'disabled')),
    failures       INTEGER NOT NULL DEFAULT 0,
    backoff_until  INTEGER,
    last_error     TEXT,
    last_ok_at     INTEGER,
    created_at     INTEGER NOT NULL,
    updated_at     INTEGER NOT NULL
) STRICT;

-- Which instance may use which indexer. `categories_json` empty = every category.
CREATE TABLE indexer_link (
    indexer_id      INTEGER NOT NULL REFERENCES indexer(id) ON DELETE CASCADE,
    instance_id     INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    enabled         INTEGER NOT NULL DEFAULT 1,
    categories_json TEXT    NOT NULL DEFAULT '[]',
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL,
    PRIMARY KEY (indexer_id, instance_id)
) STRICT;
CREATE INDEX indexer_link_instance ON indexer_link(instance_id);

-- The key an instance sends to /torznab (spec §5.1). Encrypted, so a later sync can push it again.
CREATE TABLE proxy_key (
    instance_id  INTEGER PRIMARY KEY REFERENCES instance(id) ON DELETE CASCADE,
    -- AAD `proxykey:<instance id>`.
    key_enc      BLOB    NOT NULL,
    created_at   INTEGER NOT NULL,
    rotated_at   INTEGER NOT NULL,
    last_used_at INTEGER
) STRICT;

-- Parsed, validated results; never holds an upstream key (release links are encrypted).
CREATE TABLE cache_entry (
    key          BLOB    PRIMARY KEY,
    indexer_id   INTEGER NOT NULL REFERENCES indexer(id) ON DELETE CASCADE,
    kind         TEXT    NOT NULL CHECK (kind IN ('caps', 'rss', 'search')),
    body         BLOB    NOT NULL,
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
