-- Deleting an indexer left its id in client_key.indexer_ids. Indexer ids can be reused, so such an
-- id could later open a new indexer, and a save of the key was refused. Drop the ids of indexers
-- that are gone; a key left with none is switched off, as an empty list means every indexer.
-- Deleting an indexer now does the same (src/db/clients.rs, prune_indexers).
UPDATE client_key SET enabled = 0
WHERE json_array_length(indexer_ids) > 0
  AND NOT EXISTS (SELECT 1 FROM json_each(client_key.indexer_ids) j JOIN indexer i ON i.id = j.value);

UPDATE client_key SET indexer_ids = (
    SELECT json_group_array(id) FROM (
        SELECT i.id FROM json_each(client_key.indexer_ids) j JOIN indexer i ON i.id = j.value ORDER BY i.id))
WHERE EXISTS (
    SELECT 1 FROM json_each(client_key.indexer_ids) j WHERE j.value NOT IN (SELECT id FROM indexer));
