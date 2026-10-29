-- An indexer that announces id search (tvdbid, imdbid, …) but answers it with the newest releases
-- of anything (seen with nZEDb-based indexers): predatarr leaves the ids out and searches it by the
-- library item's title instead, as the *arr does for an indexer without id search.
ALTER TABLE indexer ADD COLUMN ignores_ids INTEGER NOT NULL DEFAULT 0 CHECK (ignores_ids IN (0, 1));
