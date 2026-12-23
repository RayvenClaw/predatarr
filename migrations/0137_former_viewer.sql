-- Names of viewers that were deleted or renamed. Behind a proxy a name without a user is an admin
-- (SPEC §8.1.2), so taking the user away gave the person more than they had: they stay a viewer
-- until a user of that name says otherwise.
CREATE TABLE former_viewer (
    username TEXT NOT NULL PRIMARY KEY COLLATE NOCASE
) STRICT, WITHOUT ROWID;
