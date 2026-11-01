-- Discovery beyond anime (docs/specs/discovery-catalogs.md): a candidate belongs to a catalog, and
-- series and films come from sources of their own.
ALTER TABLE anime_candidate ADD COLUMN catalog TEXT NOT NULL DEFAULT 'anime'
    CHECK (catalog IN ('anime', 'series', 'movies'));
CREATE INDEX anime_candidate_catalog ON anime_candidate(catalog, start_key, anilist_id);

-- `source` had a CHECK of the anime sources. A column-level CHECK goes with its column, and this
-- keeps the table: rebuilding it would cascade-delete every decision.
ALTER TABLE anime_candidate ADD COLUMN source_name TEXT NOT NULL DEFAULT 'anilist'
    CHECK (source_name IN ('anilist', 'kitsu', 'jikan', 'tvmaze', 'wikidata'));
UPDATE anime_candidate SET source_name = source;
ALTER TABLE anime_candidate DROP COLUMN source;
ALTER TABLE anime_candidate RENAME COLUMN source_name TO source;
