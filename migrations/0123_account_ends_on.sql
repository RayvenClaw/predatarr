-- The day a paid account ends, typed by the user, and which reminder was sent for it
-- (docs/specs/notifications.md §8). A day number (days since 1970-01-01); NULL = not stated.
-- `account_told`: 0 nothing yet, 1 within 14 days, 2 within 3 days, 3 ended.
ALTER TABLE indexer ADD COLUMN account_ends_on INTEGER
    CHECK (account_ends_on IS NULL OR account_ends_on BETWEEN 10957 AND 84005);
ALTER TABLE indexer ADD COLUMN account_told INTEGER NOT NULL DEFAULT 0 CHECK (account_told BETWEEN 0 AND 3);
ALTER TABLE usenet_provider ADD COLUMN account_ends_on INTEGER
    CHECK (account_ends_on IS NULL OR account_ends_on BETWEEN 10957 AND 84005);
ALTER TABLE usenet_provider ADD COLUMN account_told INTEGER NOT NULL DEFAULT 0 CHECK (account_told BETWEEN 0 AND 3);
