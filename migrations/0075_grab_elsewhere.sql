-- Grabs an indexer refused for its download limit that another linked indexer served instead
-- (indexer-proxy spec §5.9), per indexer (the one whose limit was spent) and UTC day.
ALTER TABLE indexer_usage ADD COLUMN grab_elsewhere INTEGER NOT NULL DEFAULT 0;
