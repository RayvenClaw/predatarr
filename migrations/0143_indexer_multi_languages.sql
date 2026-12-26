-- What MULTi in a release name means on this indexer (docs/specs/indexer-proxy.md §5.13): a JSON list of
-- language codes, `$original` for the title's own. Empty: not said, the *arr read such names as before.
ALTER TABLE indexer ADD COLUMN multi_languages_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(multi_languages_json));
