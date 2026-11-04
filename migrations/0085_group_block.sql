-- Release groups left out for a title after an upgrade loop (indexer-proxy spec §5.10, SPEC §5.4).
-- Keyed by the *arr's own ids (the movie, or the series of an episode), not by a library row, so a
-- re-sync keeps it; it ends by itself at `expires_at`.
CREATE TABLE group_block (
    id            INTEGER PRIMARY KEY,
    instance_id   INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    kind          TEXT    NOT NULL CHECK (kind IN ('movie', 'series')),
    arr_id        INTEGER NOT NULL,
    -- Lower case.
    release_group TEXT    NOT NULL CHECK (length(release_group) BETWEEN 1 AND 64),
    -- The looping item and the imports behind the block, for the explanation.
    item_id       INTEGER,
    imports       INTEGER NOT NULL,
    created_at    INTEGER NOT NULL,
    expires_at    INTEGER NOT NULL,
    UNIQUE (instance_id, kind, arr_id, release_group)
) STRICT;
CREATE INDEX group_block_expiry ON group_block(expires_at);
