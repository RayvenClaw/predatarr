-- The daily upgrade limit counts real upgrades (SPEC §5.2): releases the *arr
-- grabbed during one of the cycle's own searches for an item that already
-- had a file, and that were imported or are still downloading. Items merely
-- searched no longer use it up.

-- 1 when the grab is such an automatic upgrade.
ALTER TABLE grab ADD COLUMN upgrade INTEGER NOT NULL DEFAULT 0;
-- Grabs from before: an automatic hunt that searched upgrades only.
UPDATE grab SET upgrade = 1
WHERE hunt_id IN (SELECT id FROM hunt WHERE trigger = 'auto' AND upgrade_items > 0
                  AND upgrade_items = json_array_length(item_ids_json));
CREATE INDEX grab_upgrade ON grab(instance_id, grabbed_at) WHERE upgrade = 1;
