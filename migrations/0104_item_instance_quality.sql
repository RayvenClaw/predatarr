-- The quality names the Findings quality filter offers (GET /items/qualities), read from the
-- index alone instead of every item row.
CREATE INDEX item_instance_quality ON item(instance_id, quality_name);
