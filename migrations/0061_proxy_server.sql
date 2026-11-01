-- Saved outbound proxies (SPEC §7.11). An indexer, and all Usenet traffic, name one by id, so the
-- address and its credentials live in one place. Deleting one in use is refused: what used it
-- would go out directly, past the proxy the user put there.
CREATE TABLE proxy_server (
    id            INTEGER PRIMARY KEY,
    name          TEXT    NOT NULL UNIQUE COLLATE NOCASE CHECK (length(name) BETWEEN 1 AND 64),
    scheme        TEXT    NOT NULL CHECK (scheme IN ('http', 'https', 'socks5', 'socks5h')),
    host          TEXT    NOT NULL CHECK (length(host) BETWEEN 1 AND 253),
    port          INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
    username      TEXT    CHECK (username IS NULL OR length(username) BETWEEN 1 AND 255),
    -- The whole URL with its credentials, sealed under the instance key (AAD `proxy_server:<id>`).
    url_enc       BLOB    NOT NULL,
    has_password  INTEGER NOT NULL DEFAULT 0 CHECK (has_password IN (0, 1)),
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL,
    last_test_at  INTEGER,
    last_test_ok  INTEGER CHECK (last_test_ok IS NULL OR last_test_ok IN (0, 1)),
    last_exit_ip  TEXT
) STRICT;

-- Sealed values can only be read in Rust: `proxy::adopt_legacy` turns each into a `proxy_server` at
-- the next start. Until then the indexer stays unusable rather than going out directly.
ALTER TABLE indexer RENAME COLUMN proxy_url_enc TO legacy_proxy_url_enc;
ALTER TABLE indexer ADD COLUMN proxy_id INTEGER REFERENCES proxy_server(id) ON DELETE RESTRICT;
CREATE INDEX indexer_proxy ON indexer(proxy_id);

-- All NNTP connections, and the NZB a stream fetches when its indexer has no proxy of its own.
ALTER TABLE stream_settings ADD COLUMN proxy_id INTEGER REFERENCES proxy_server(id) ON DELETE RESTRICT;
