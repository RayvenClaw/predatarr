-- An episode's number across the whole series, as Sonarr has it (`absoluteEpisodeNumber`): anime
-- searches name an episode by it, and language titles turn it into the season/episode form German
-- releases use (docs/specs/language-titles.md §7.2). NULL when Sonarr has none.
ALTER TABLE item ADD COLUMN absolute_episode INTEGER CHECK (absolute_episode IS NULL OR absolute_episode BETWEEN 1 AND 100000);
