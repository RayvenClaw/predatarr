-- NZB files the user saved from a stream (docs/specs/nzb-library.md). `body_enc` and `password_enc` are
-- sealed with the secret key; `body_enc` stays the last column so a list never touches its pages.
CREATE TABLE nzb_library (
    id             INTEGER PRIMARY KEY,
    name           TEXT    NOT NULL CHECK (length(name) BETWEEN 1 AND 255),
    indexer        TEXT,
    digest         BLOB    NOT NULL UNIQUE CHECK (length(digest) = 32),
    files          INTEGER NOT NULL CHECK (files >= 0),
    posted_bytes   INTEGER NOT NULL CHECK (posted_bytes >= 0),
    nzb_bytes      INTEGER NOT NULL CHECK (nzb_bytes >= 0),
    created_at     INTEGER NOT NULL,
    last_played_at INTEGER,
    password_enc   BLOB,
    body_enc       BLOB    NOT NULL
) STRICT;
