-- Deleting an indexer scanned title_yield once per deleted row, and deleting a client key scanned
-- indexer_request: neither foreign key had an index a delete could use (the existing one on
-- indexer_request is partial, which SQLite does not use for the foreign key check). The
-- every_foreign_key_has_an_index test in tests/db_writes.rs keeps this from happening again.
CREATE INDEX title_yield_indexer ON title_yield(indexer_id);

DROP INDEX indexer_request_client;
CREATE INDEX indexer_request_client ON indexer_request(client_id, id);

-- Deleting a saved NZB scanned stream_position: its index on library_id is partial too.
CREATE INDEX stream_position_library_fk ON stream_position(library_id);
