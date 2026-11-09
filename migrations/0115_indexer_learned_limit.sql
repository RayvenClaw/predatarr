-- The daily query limit learned from an indexer's own rate limiting (indexer-proxy spec §8.2):
-- what it let through on a day it refused for a long wait below the limit set here.
ALTER TABLE indexer ADD COLUMN learned_queries_per_day INTEGER CHECK (learned_queries_per_day IS NULL OR learned_queries_per_day >= 1);
ALTER TABLE indexer ADD COLUMN learned_at INTEGER;
