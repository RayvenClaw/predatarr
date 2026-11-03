-- Unclear subtitle data alone decides the finding (SPEC §4.2, `undetermined_subtitles`): with that
-- data clear the item would be ok if the subtitles are there and a violation if they are not. The
-- Findings page and the target preview count these.
ALTER TABLE finding ADD COLUMN subs_unclear INTEGER NOT NULL DEFAULT 0;
