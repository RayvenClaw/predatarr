-- A manual hunt of a whole season or series (Findings group rows) is asked for as season searches:
-- 'season' on a queued item makes the cycle send a SeasonSearch for its season instead of
-- an EpisodeSearch (docs/SPEC.md §5.2).
ALTER TABLE item_hunt ADD COLUMN queued_scope TEXT CHECK (queued_scope IS NULL OR queued_scope = 'season');
