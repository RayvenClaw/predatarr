-- The *arr's Torznab/Newznab entries, as the release filter needs them (docs/specs/release-filter.md
-- §6.5): JSON [{"base_url", "multi_languages": [language ids]}]. Never the entries' API keys.
ALTER TABLE arr_cache ADD COLUMN indexers_json TEXT NOT NULL DEFAULT '[]';
