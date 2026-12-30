-- A decision the *arr could not take at the moment (busy, restarting, no answer) is tried again
-- (docs/specs/queue-automation.md §5.11, docs/specs/anime-discovery.md §6).
-- How often it was tried in vain, and when it is due again (NULL: at the next occasion).
ALTER TABLE queue_action ADD COLUMN attempts INTEGER NOT NULL DEFAULT 0;
ALTER TABLE queue_action ADD COLUMN retry_at INTEGER;
-- What was sent to the *arr while its outcome is not known, to look that up instead of sending it twice.
ALTER TABLE queue_action ADD COLUMN sent_json TEXT;
ALTER TABLE discovery_decision ADD COLUMN attempts INTEGER NOT NULL DEFAULT 0;
ALTER TABLE discovery_decision ADD COLUMN retry_at INTEGER;
