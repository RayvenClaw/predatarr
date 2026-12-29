-- When a finished download was last judged (docs/specs/queue-automation.md §5): a scan judges a limited number,
-- the ones that have waited longest for it first, so that a long queue is judged in turn. NULL if it never was.
ALTER TABLE queue_seen ADD COLUMN judged_at INTEGER;
