-- Searches in a row that brought nothing for the item (SPEC §5.4): each one doubles the wait after
-- the next, up to the instance's `cooldown_max`. Evidence that something changed sets it back to 0.
ALTER TABLE item_hunt ADD COLUMN empty_searches INTEGER NOT NULL DEFAULT 0;
