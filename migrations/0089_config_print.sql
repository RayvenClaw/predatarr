-- A fingerprint of the *arr setup that decides whether a search can find anything (quality profiles,
-- custom formats, indexers, download clients), taken at each full sync (docs/SPEC.md §5.4). When it
-- changes, release checks made before are stale and given-up items can be armed again.
ALTER TABLE checkpoint ADD COLUMN config_print TEXT;
ALTER TABLE checkpoint ADD COLUMN config_changed_at INTEGER;
-- 1 while a change is waiting for a person to re-arm the given-up items (or to ignore it).
ALTER TABLE checkpoint ADD COLUMN rearm_pending INTEGER NOT NULL DEFAULT 0;

-- The automatic option is on for instances made from now on; instances that exist keep today's
-- behaviour until someone turns it on.
UPDATE instance SET settings_json = json_set(settings_json, '$.rearm_on_config_change', json('false'))
WHERE json_valid(settings_json);
