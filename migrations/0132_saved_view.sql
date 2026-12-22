-- Findings filters a person saved under a name (SPEC §9.2.1), and where they are pinned. `owner` is
-- the principal as the audit log names it (`user:anna`), like `stream_position.actor`.
CREATE TABLE saved_view (
    id         INTEGER PRIMARY KEY,
    owner      TEXT    NOT NULL,
    name       TEXT    NOT NULL COLLATE NOCASE,
    -- The page's query string without its `?`.
    query      TEXT    NOT NULL,
    sidebar    INTEGER NOT NULL DEFAULT 0 CHECK (sidebar IN (0, 1)),
    dashboard  INTEGER NOT NULL DEFAULT 0 CHECK (dashboard IN (0, 1)),
    created_at INTEGER NOT NULL,
    UNIQUE (owner, name)
) STRICT;
