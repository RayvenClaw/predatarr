-- How a series' release names number its episodes where they differ from the *arr's, once a person
-- confirmed it on an import (docs/specs/queue-automation.md §12): the name's episode number minus
-- the *arr's is `shift`.
CREATE TABLE episode_offset (
    id            INTEGER PRIMARY KEY,
    instance_id   INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    series_arr_id INTEGER NOT NULL,
    -- The season the name gives; -1 for an absolute number without one.
    name_season   INTEGER NOT NULL,
    -- The *arr's season of the episode.
    season        INTEGER NOT NULL,
    shift         INTEGER NOT NULL,
    created_at    INTEGER NOT NULL,
    UNIQUE (instance_id, series_arr_id, name_season, season, shift)
) STRICT;
