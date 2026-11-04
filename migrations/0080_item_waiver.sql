-- What a person waived for one item (SPEC §4.4): violation kinds the hunt leaves alone for good
-- ("stop hunting subtitles, keep hunting quality"), and the current file accepted as it is, which
-- holds while the file stays the same (`file_key`: the *arr's file id and size) and clears itself
-- when it changes. Bazarr confirming a subtitle the *arr data cannot show also lands here, as a
-- subtitle waiver for that file (`file_source` 'bazarr').
CREATE TABLE item_waiver (
    item_id     INTEGER PRIMARY KEY REFERENCES item(id) ON DELETE CASCADE,
    -- Bitmask as in finding.kinds: quality 2, audio 4, subtitle 8.
    kinds       INTEGER NOT NULL DEFAULT 0 CHECK (kinds & ~14 = 0),
    file_key    TEXT,
    file_kinds  INTEGER NOT NULL DEFAULT 0 CHECK (file_kinds & ~14 = 0),
    file_source TEXT CHECK (file_source IN ('user', 'bazarr')),
    note        TEXT,
    updated_at  INTEGER NOT NULL
) STRICT;

-- The kinds a waiver took off the finding (the status follows what is left).
ALTER TABLE finding ADD COLUMN waived INTEGER NOT NULL DEFAULT 0;
