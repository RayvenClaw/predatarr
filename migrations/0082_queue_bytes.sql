-- Bytes still to download in the *arr queue, as of the last queue check (docs/specs/queue-automation.md
-- §5.9). NULL until a check ran; the hunt's byte gate (max_queue_gb) and the instance page read it.
ALTER TABLE checkpoint ADD COLUMN queue_bytes INTEGER;
