-- Kept NZBs and release images of the manual search (docs/specs/indexer-proxy.md §8.8).
--
-- `link_key` is SHA-256("search-nzb" || indexer id || link URL) in hex: the same release link always
-- has the same key, so a later search finds what an earlier one fetched. `body_enc` is the sealed NZB
-- (zlib + XChaCha, AAD `search_nzb:<key>:body`). Kept for good; they go with their indexer.
CREATE TABLE search_nzb (
    link_key   TEXT PRIMARY KEY,
    indexer_id INTEGER NOT NULL REFERENCES indexer (id) ON DELETE CASCADE,
    nzb_bytes  INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    body_enc   BLOB NOT NULL
) STRICT;
CREATE INDEX search_nzb_indexer ON search_nzb (indexer_id);

-- A release whose pictures were downloaded (none, when its NZB holds none). `bytes` is what its
-- files take on disk; the cache stays under its cap by deleting the oldest sets.
CREATE TABLE search_image_set (
    link_key   TEXT PRIMARY KEY,
    indexer_id INTEGER NOT NULL REFERENCES indexer (id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    bytes      INTEGER NOT NULL
) STRICT;
CREATE INDEX search_image_set_indexer ON search_image_set (indexer_id);
CREATE INDEX search_image_set_created ON search_image_set (created_at);

-- One picture of a set. `file` is the random name of its sealed file under
-- `<data dir>/search-images/`; `mime` is what its first bytes show. A picture is served as immutable
-- under its id, so an id is never given out twice (AUTOINCREMENT).
CREATE TABLE search_image (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    link_key TEXT NOT NULL REFERENCES search_image_set (link_key) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    mime     TEXT NOT NULL,
    bytes    INTEGER NOT NULL,
    file     TEXT NOT NULL UNIQUE
) STRICT;
CREATE UNIQUE INDEX search_image_set_position ON search_image (link_key, position);
