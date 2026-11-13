-- What the NZB Library's search shows of a kept NZB (docs/specs/indexer-proxy.md §8.8, "Finding them
-- again"). A table of its own, so a list never touches the pages of `search_nzb.body_enc`. `name_enc`
-- is the release's title and `password_enc` a `{{key}}` from it, both sealed with the secret key (AAD
-- `search_nzb:<key>:name` and `:password`): a release found by a manual search is named nowhere in the
-- clear. `digest` is the SHA-256 of the NZB, which is what the library knows its entries by. A kept
-- NZB from before this table gets its row when it is next used.
CREATE TABLE search_nzb_info (
    link_key     TEXT PRIMARY KEY REFERENCES search_nzb (link_key) ON DELETE CASCADE,
    indexer_id   INTEGER NOT NULL REFERENCES indexer (id) ON DELETE CASCADE,
    digest       BLOB    NOT NULL CHECK (length(digest) = 32),
    files        INTEGER NOT NULL CHECK (files >= 0),
    posted_bytes INTEGER NOT NULL CHECK (posted_bytes >= 0),
    nzb_bytes    INTEGER NOT NULL CHECK (nzb_bytes >= 0),
    created_at   INTEGER NOT NULL,
    name_enc     BLOB    NOT NULL,
    password_enc BLOB
) STRICT;
CREATE INDEX search_nzb_info_indexer ON search_nzb_info (indexer_id);
CREATE INDEX search_nzb_info_created ON search_nzb_info (created_at);
