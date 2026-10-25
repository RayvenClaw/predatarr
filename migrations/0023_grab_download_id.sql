-- Which download a hunt's grab started, as the *arr's history names it (`downloadId`). The
-- import (or failure) of that very download is what ends the grab; an import of another release
-- for the same item, such as a manual one, no longer settles it.
ALTER TABLE grab ADD COLUMN download_id TEXT;
