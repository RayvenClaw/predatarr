-- The completeness check of a Usenet release before the *arr gets it (indexer-proxy spec §5.8).
-- `grab_check` = sample a few articles of every NZB fetched through `/dl` with the stream's Usenet
-- providers and refuse a clearly incomplete release. On by default: it only acts when a provider is
-- set up, and without one nothing changes.
ALTER TABLE stream_settings ADD COLUMN grab_check INTEGER NOT NULL DEFAULT 1 CHECK (grab_check IN (0, 1));

-- Per indexer and UTC day: releases checked, refused as incomplete, and left undecided (the
-- providers did not answer in time).
ALTER TABLE indexer_usage ADD COLUMN grab_checks INTEGER NOT NULL DEFAULT 0;
ALTER TABLE indexer_usage ADD COLUMN grab_incomplete INTEGER NOT NULL DEFAULT 0;
ALTER TABLE indexer_usage ADD COLUMN grab_unchecked INTEGER NOT NULL DEFAULT 0;
