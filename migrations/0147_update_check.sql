-- The optional check for new versions (docs/specs/updates.md): off until someone switches it on.
CREATE TABLE update_check (
    id            INTEGER PRIMARY KEY CHECK (id = 1),
    enabled       INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
    last_run_at   INTEGER,
    last_ok_at    INTEGER,
    -- A fixed code; NULL after a check that worked. Details are in the log.
    last_error    TEXT,
    -- The releases newer than the version that asked, newest first (JSON, `updates::VersionNotes`).
    releases_json TEXT
) STRICT;
-- The version whose changes a user has seen in "What's new"; NULL: none yet.
ALTER TABLE "user" ADD COLUMN news_seen TEXT;
