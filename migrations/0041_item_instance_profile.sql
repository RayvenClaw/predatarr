-- The preflight counts an instance's items per quality profile. Without an index that covers both
-- columns it read every item row (wide: file and tag JSON) of the instance: 113 ms at 200 000
-- items, 11 ms through this one.
CREATE INDEX item_instance_profile ON item(instance_id, quality_profile_id);
