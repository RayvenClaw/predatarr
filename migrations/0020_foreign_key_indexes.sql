-- Every foreign key gets an index that starts with its child columns. Deleting a parent row looks
-- its children up by the key; without such an index (a partial one does not count) SQLite scans
-- the child table once per deleted row. Deleting a large instance's items scanned the outcome and
-- grab tables once per item while holding the write lock. tests/db_writes.rs keeps this true.
CREATE INDEX item_outcome_item ON item_outcome(item_id);
CREATE INDEX grab_item ON grab(item_id);
CREATE INDEX discovery_decision_instance ON discovery_decision(instance_id);
CREATE INDEX discovery_decision_rule ON discovery_decision(rule_id);
CREATE INDEX file_cache_indexer ON file_cache(indexer_id);
CREATE INDEX title_stat_indexer ON title_stat(indexer_id);
CREATE INDEX title_rename_log_media ON title_rename_log(media_id);
