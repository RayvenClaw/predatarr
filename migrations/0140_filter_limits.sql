-- What the release filter needs to judge sizes and the words of release profiles
-- (docs/specs/release-filter.md §4.4, §4.5).
--
-- arr_cache.limits_json: the *arr's sizes per quality, its largest size and its enabled release
-- profiles (`ArrLimits`). item.runtime: minutes, NULL when the *arr does not know them (for an episode
-- without its own the series'). item.renumbered: releases of the series may number the episode in
-- another way. filter_day: the two rules' removals.
ALTER TABLE arr_cache ADD COLUMN limits_json TEXT NOT NULL DEFAULT '{}';
ALTER TABLE item ADD COLUMN runtime INTEGER CHECK (runtime IS NULL OR runtime BETWEEN 1 AND 10000);
ALTER TABLE item ADD COLUMN renumbered INTEGER NOT NULL DEFAULT 1 CHECK (renumbered IN (0, 1));
ALTER TABLE filter_day ADD COLUMN size_limit INTEGER NOT NULL DEFAULT 0;
ALTER TABLE filter_day ADD COLUMN release_profile INTEGER NOT NULL DEFAULT 0;

-- Read the runtimes now, not with the next daily sync.
UPDATE checkpoint SET last_full_sync_at = NULL;
