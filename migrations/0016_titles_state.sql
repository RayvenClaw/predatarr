-- The wanted set an IMDb pass last ran for: an unchanged dataset (HTTP 304) is only a reason to skip
-- when the library has not gained titles since (docs/specs/language-titles.md §5.2).
ALTER TABLE title_source_state ADD COLUMN wanted_hash TEXT;
