-- Folders of the NZB Library (docs/specs/nzb-library.md). Row 1 is the Unsorted folder: it stays at the
-- top and cannot be deleted, and a saved NZB lands in it. A folder shows `icon` (an icon library's name),
-- or `image` (`image_version` is its digest, for the URL), or the plain folder icon. `image` is the last
-- column so a list never touches its pages.
CREATE TABLE nzb_folder (
    id            INTEGER PRIMARY KEY,
    parent_id     INTEGER REFERENCES nzb_folder (id),
    name          TEXT    NOT NULL CHECK (length(name) BETWEEN 1 AND 255),
    created_at    INTEGER NOT NULL,
    icon          TEXT    CHECK (length(icon) BETWEEN 1 AND 64),
    image_type    TEXT,
    image_version TEXT,
    image         BLOB,
    CHECK (id <> 1 OR parent_id IS NULL),
    CHECK (icon IS NULL OR image IS NULL),
    CHECK ((image IS NULL) = (image_type IS NULL) AND (image IS NULL) = (image_version IS NULL))
) STRICT;

CREATE INDEX nzb_folder_parent ON nzb_folder (parent_id);

INSERT INTO nzb_folder (id, name, created_at) VALUES (1, 'Unsorted', unixepoch());

-- Rebuilt, not altered: an added column would land behind `body_enc`, and every list would then walk
-- the sealed bodies to reach it.
CREATE TABLE nzb_library_rebuilt (
    id             INTEGER PRIMARY KEY,
    name           TEXT    NOT NULL CHECK (length(name) BETWEEN 1 AND 255),
    indexer        TEXT,
    digest         BLOB    NOT NULL UNIQUE CHECK (length(digest) = 32),
    files          INTEGER NOT NULL CHECK (files >= 0),
    posted_bytes   INTEGER NOT NULL CHECK (posted_bytes >= 0),
    nzb_bytes      INTEGER NOT NULL CHECK (nzb_bytes >= 0),
    created_at     INTEGER NOT NULL,
    last_played_at INTEGER,
    folder_id      INTEGER NOT NULL DEFAULT 1 REFERENCES nzb_folder (id),
    password_enc   BLOB,
    body_enc       BLOB    NOT NULL
) STRICT;

INSERT INTO nzb_library_rebuilt
    (id, name, indexer, digest, files, posted_bytes, nzb_bytes, created_at, last_played_at, password_enc, body_enc)
SELECT id, name, indexer, digest, files, posted_bytes, nzb_bytes, created_at, last_played_at, password_enc, body_enc
FROM nzb_library;

DROP TABLE nzb_library;
ALTER TABLE nzb_library_rebuilt RENAME TO nzb_library;

CREATE INDEX nzb_library_folder ON nzb_library (folder_id);
