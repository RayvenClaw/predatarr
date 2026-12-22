-- Whether predatarr names itself Sonarr to this indexer (docs/specs/indexer-proxy.md §9.1): some
-- indexers answer only the programs on their list. Off unless the user switches it on.
ALTER TABLE indexer ADD COLUMN identify_as_sonarr INTEGER NOT NULL DEFAULT 0 CHECK (identify_as_sonarr IN (0, 1));
