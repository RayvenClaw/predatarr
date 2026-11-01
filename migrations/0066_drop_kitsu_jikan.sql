-- Kitsu and Jikan are gone as discovery sources.
-- The settings are read with deny_unknown_fields, so a stored file that still named these would
-- silently fall back to the defaults, and with them turn discovery off.
UPDATE discovery_settings
SET settings_json = json_remove(settings_json, '$.source_failover_after', '$.kitsu_fallback', '$.jikan_fallback');

-- Their records name hosts that are no longer on the cover allowlist, and their decisions go with
-- them. A show AniList lists comes back from AniList on the next run. The CHECK on `source` keeps
-- the two names: dropping them means the column swap of 0062, for values nothing writes any more.
DELETE FROM anime_candidate WHERE source IN ('kitsu', 'jikan');
