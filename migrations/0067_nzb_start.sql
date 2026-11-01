-- What the start of a saved release learned, so the next play need not ask Usenet again
-- (docs/specs/nzb-library.md). A table of its own, like `nzb_poster`: a list reads only `bytes`, and
-- `facts_enc`, sealed with the secret key, stays the last column so that never touches its pages.
CREATE TABLE nzb_start (
    entry_id   INTEGER PRIMARY KEY REFERENCES nzb_library (id) ON DELETE CASCADE,
    updated_at INTEGER NOT NULL,
    bytes      INTEGER NOT NULL CHECK (bytes >= 0),
    facts_enc  BLOB    NOT NULL
) STRICT;
