-- Daily limit on automatic upgrades: each hunt records how many of its
-- items were upgrades (quality, audio, subtitle) picked by the cycle.
ALTER TABLE hunt ADD COLUMN upgrade_items INTEGER NOT NULL DEFAULT 0;
