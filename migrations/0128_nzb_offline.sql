-- Library entries downloaded to disk (docs/specs/nzb-library.md, Offline copies). The articles are
-- sealed files under PREDATARR_OFFLINE_DIR; this row says how far the download of an entry is.
CREATE TABLE nzb_offline (
    entry_id  INTEGER PRIMARY KEY REFERENCES nzb_library (id) ON DELETE CASCADE,
    state     TEXT NOT NULL CHECK (state IN ('queued', 'downloading', 'done', 'failed')),
    total     INTEGER NOT NULL DEFAULT 0,
    done      INTEGER NOT NULL DEFAULT 0,
    missing   INTEGER NOT NULL DEFAULT 0,
    bytes     INTEGER NOT NULL DEFAULT 0,
    error     TEXT,
    queued_at INTEGER NOT NULL
) STRICT;
