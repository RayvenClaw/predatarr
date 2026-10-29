-- Upgrade loops: an item the *arr grabbed and imported again and again while it still violates its
-- target (the release said "German" but brought only a commentary track, a bad parse, a custom
-- format that scores the wrong thing). The hunt stops searching it for `loop_retry_after` and says
-- why, from the imports on record.

-- What a hunt's grab brought: the release's name and group (from the *arr's grab event), and, for
-- an import that did not fix the item, the violation kinds and audio languages of the file it left.
ALTER TABLE grab ADD COLUMN release TEXT;
ALTER TABLE grab ADD COLUMN release_group TEXT;
ALTER TABLE grab ADD COLUMN kinds INTEGER;
ALTER TABLE grab ADD COLUMN audio TEXT;

-- When the item was taken out of the hunt as a loop (state `looping`), and from when imports count
-- towards a loop: a retry or a reset starts counting afresh.
ALTER TABLE item_hunt ADD COLUMN looped_at INTEGER;
ALTER TABLE item_hunt ADD COLUMN loop_since INTEGER;
