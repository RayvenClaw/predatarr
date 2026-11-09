-- A daily search limit per client key (indexer-proxy spec §5.11): a tool such as cross-seed can
-- otherwise spend a private tracker's whole daily API limit on its first run.
ALTER TABLE client_key ADD COLUMN queries_per_day INTEGER CHECK (queries_per_day IS NULL OR queries_per_day BETWEEN 1 AND 1000000);
ALTER TABLE client_usage ADD COLUMN queries INTEGER NOT NULL DEFAULT 0;
