-- Anime movies → Radarr (docs/specs/anime-discovery.md §5.3, §6.5).

-- A movie's TMDB movie id. Shows keep using tvdb_id/tvdb_season; for a movie
-- those stay NULL (its franchise's TVDB answers live in detail_json).
ALTER TABLE anime_mapping ADD COLUMN tmdb_id INTEGER;

-- TMDB movies a user picked. They always win and survive refreshes.
-- (anime_manual_mapping requires a TVDB id, which a film has none of.)
CREATE TABLE anime_manual_movie_mapping (
    anilist_id INTEGER PRIMARY KEY,
    tmdb_id    INTEGER NOT NULL CHECK (tmdb_id > 0),
    set_by     TEXT    NOT NULL,
    set_at     INTEGER NOT NULL
) STRICT;

-- discovery_decision.sonarr_series_id now holds the id of whatever the
-- decision's instance created or touched: a Sonarr series, or for an
-- `add_movie` plan the Radarr movie. Renaming a column is not worth a table
-- rebuild; the API reports it as `radarr_movie_id` for movies.
