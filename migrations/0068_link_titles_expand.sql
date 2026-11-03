-- Per-link switch for language title searches (docs/specs/language-titles.md §4): an indexer that
-- is slow or tight on queries can be left out while the instance keeps expanding on the others.
ALTER TABLE indexer_link ADD COLUMN titles_expand INTEGER NOT NULL DEFAULT 1;
