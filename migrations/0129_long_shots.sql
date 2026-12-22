-- How many of a hunt's search units went to long shots (SPEC §5.2.1): upgrades that by past results
-- are far less likely than the average to be fixed by a search. They get a share of the day's searches.
ALTER TABLE hunt ADD COLUMN long_shots INTEGER NOT NULL DEFAULT 0;
