-- Deleting a download client sets instance.queue_client_id to NULL (0116): SQLite finds the rows
-- to change through the foreign key, so it needs a full index on it (tests/db_writes.rs).
CREATE INDEX instance_queue_client ON instance(queue_client_id);
