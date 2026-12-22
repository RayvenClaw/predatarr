-- Moments: spots in a saved video a person marked, with a note (docs/specs/moments.md). `owner` is the
-- principal as the audit log names it (`user:anna`), like `stream_position.actor`.
CREATE TABLE moment (
    id         INTEGER PRIMARY KEY,
    owner      TEXT    NOT NULL,
    library_id INTEGER NOT NULL REFERENCES nzb_library (id) ON DELETE CASCADE,
    -- The file that played, as the release names it: which video of a season pack it is.
    video      TEXT    NOT NULL,
    -- The release held no other video, so whatever plays of this entry is the one.
    only_video INTEGER NOT NULL CHECK (only_video IN (0, 1)),
    at_ms      INTEGER NOT NULL CHECK (at_ms >= 0),
    note       TEXT    NOT NULL,
    created_at INTEGER NOT NULL
) STRICT;
CREATE INDEX moment_owner ON moment (owner, created_at);
CREATE INDEX moment_library ON moment (library_id, owner);
