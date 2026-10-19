-- "Is a fix out there?" (SPEC §6.4): the result of the last release check of an
-- item. A check asks the *arr for the releases it finds (an interactive search)
-- and judges them against the item's target; nothing is grabbed.
CREATE TABLE release_check (
    item_id      INTEGER PRIMARY KEY REFERENCES item(id) ON DELETE CASCADE,
    checked_at   INTEGER NOT NULL,
    -- The item's file when checked (0: none); a different file makes the result stale.
    file_id      INTEGER NOT NULL,
    -- fixable, rejected, nothing_better, no_releases, unverifiable.
    verdict      TEXT    NOT NULL,
    -- Releases the *arr returned / that would fix the item / of those the *arr would grab /
    -- that the release names cannot settle.
    total        INTEGER NOT NULL,
    better       INTEGER NOT NULL,
    grabbable    INTEGER NOT NULL,
    unverifiable INTEGER NOT NULL,
    -- The best fixing release and the most common reasons the *arr rejects them.
    detail_json  TEXT    NOT NULL DEFAULT '{}'
) STRICT;
CREATE INDEX release_check_at ON release_check(checked_at);
