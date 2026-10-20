-- What the *arr itself says holds a finished download back
-- (docs/specs/queue-automation.md §5.3).

-- not_upgrade, matched_by_id or other; NULL when the *arr gave no message.
ALTER TABLE queue_seen ADD COLUMN arr_block TEXT;
-- The *arr's message lines, joined by newlines and clipped.
ALTER TABLE queue_seen ADD COLUMN arr_message TEXT;
