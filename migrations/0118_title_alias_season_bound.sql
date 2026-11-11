-- Sonarr ties some of a series' alternate titles to one season ("Title III" is season 3 of
-- "Title"). Such a title is searched for, but a release under it is never renamed to the series'
-- own title: the rename would lose the season (language-titles spec §6.5). Rows written before
-- this read 0 until the next library sync stores what Sonarr says.
ALTER TABLE title_alias ADD COLUMN season_bound INTEGER NOT NULL DEFAULT 0 CHECK (season_bound IN (0, 1));
