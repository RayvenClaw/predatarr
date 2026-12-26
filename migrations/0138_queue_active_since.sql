-- Since when a download client has been working on a queue entry without a break (docs/specs/queue-automation.md
-- §5): only that time can make it a stalled download, not the days it waited its turn or was paused. NULL while
-- the client does not work on it; an entry from before this starts its count at the next scan.
ALTER TABLE queue_seen ADD COLUMN active_since INTEGER;
