-- A full index for the `indexer_request.arr_request_id` foreign key. The partial one from 0035
-- (`WHERE arr_request_id IS NOT NULL`) is not one `tests/db_writes.rs` accepts as covering it: the
-- check counts full indexes only, so each `ON DELETE SET NULL` from the janitor's ring trim is
-- known to find its rows without a scan.
DROP INDEX indexer_request_arr;
CREATE INDEX indexer_request_arr ON indexer_request(arr_request_id);
