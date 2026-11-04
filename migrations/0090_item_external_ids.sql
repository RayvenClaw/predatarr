-- A title removed from the *arr and added again gets new ids there, and the item rows with them. The
-- external ids (TMDB, TVDB, IMDb) are what tells it is the same title, so its ignores, notes, hunt state
-- and outcome history can be carried over (docs/SPEC.md §5.1). For an episode they are the series'.
ALTER TABLE item ADD COLUMN tmdb_id INTEGER;
ALTER TABLE item ADD COLUMN tvdb_id INTEGER;
ALTER TABLE item ADD COLUMN imdb_id TEXT;
CREATE INDEX item_tmdb ON item(instance_id, tmdb_id);
CREATE INDEX item_tvdb ON item(instance_id, tvdb_id);
CREATE INDEX item_imdb ON item(instance_id, imdb_id);

-- What an item that disappeared had worth keeping, for 30 days: if an item with the same external id
-- (and season and episode) shows up, it gets this back. Written when the item is deleted, read when
-- items are inserted; never per item at sync time.
CREATE TABLE item_ghost (
    id          INTEGER PRIMARY KEY,
    instance_id INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    kind        TEXT    NOT NULL CHECK (kind IN ('movie', 'episode')),
    tmdb_id     INTEGER,
    tvdb_id     INTEGER,
    imdb_id     TEXT,
    season      INTEGER,
    episode     INTEGER,
    removed_at  INTEGER NOT NULL,
    state_json  TEXT    NOT NULL
) STRICT;
CREATE INDEX item_ghost_instance ON item_ghost(instance_id, removed_at);
