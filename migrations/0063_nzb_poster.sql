-- Posters of the NZB Library (docs/specs/nzb-library.md). A table of their own: `nzb_library` would have
-- to be rebuilt to take columns ahead of `body_enc`, rewriting every sealed body, and most lists read a
-- poster's version only. `image_version` is the image's digest, for the URL. `image` is the last column,
-- so reading the version never touches the image's pages.
CREATE TABLE nzb_poster (
    entry_id      INTEGER PRIMARY KEY REFERENCES nzb_library (id) ON DELETE CASCADE,
    image_type    TEXT NOT NULL,
    image_version TEXT NOT NULL,
    image         BLOB NOT NULL
) STRICT;
