-- The title order within one instance: Findings narrowed to an instance sorted all its items for
-- every page, because `item_sort` starts with the title and the instance's own index has no order.
-- `ANALYZE` gives the planner this index's numbers now, not at the next `PRAGMA optimize`.
CREATE INDEX item_instance_sort ON item(instance_id, sort_title, season, episode, id);
ANALYZE item;
