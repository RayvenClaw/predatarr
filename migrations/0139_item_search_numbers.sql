-- The seasons and episodes Sonarr may search an episode by, as JSON pairs ([[2,1]]), where that is not
-- only its own number: the scene counts some series otherwise than TVDB, and an alternate title can have
-- a season of its own (docs/specs/release-filter.md §3.1). The release filter finds the episode of a
-- search by them. NULL when Sonarr searches by the episode's own number alone.
ALTER TABLE item ADD COLUMN search_numbers TEXT;

-- Read them from every Sonarr now, not with the next daily sync.
UPDATE checkpoint SET last_full_sync_at = NULL WHERE instance_id IN (SELECT id FROM instance WHERE kind = 'sonarr');
