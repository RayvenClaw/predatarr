-- predatarr names itself to every indexer (docs/specs/indexer-proxy.md §9.1): the switch that named it
-- Sonarr (0136) is gone.
ALTER TABLE indexer DROP COLUMN identify_as_sonarr;
