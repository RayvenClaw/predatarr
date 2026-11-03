-- A refused API key no longer turns an indexer off for good (indexer-proxy spec §8.2): it is tried
-- again after 1 h, 6 h, then every 24 h. `auth_retries` counts the refusals in a row; a good answer
-- (or an edit of the connection) resets it. Indexers disabled before are tried again at their next
-- request.
ALTER TABLE indexer ADD COLUMN auth_retries INTEGER NOT NULL DEFAULT 0;
