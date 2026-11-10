-- A saved download client linked to an instance so predatarr can read its queue, read-only:
-- paused, speed, free disk, and where each of the *arr's downloads stands (queue-automation §5.10).
-- NULL: none linked. Deleting the client unlinks it.
ALTER TABLE instance ADD COLUMN queue_client_id INTEGER REFERENCES download_client (id) ON DELETE SET NULL;
