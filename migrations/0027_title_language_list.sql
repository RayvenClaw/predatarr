-- The three title language switches (titles_lang_de/en/ja) become one list of language codes,
-- titles_languages. Settings are read with unknown fields denied, so a row left with the old
-- keys would fall back to the defaults: rewrite them. An absent switch was on (the default).
UPDATE instance
SET settings_json = json_remove(
        json_set(settings_json, '$.titles_languages', json(
            '[' || rtrim(
                CASE WHEN coalesce(json_extract(settings_json, '$.titles_lang_de'), 1) THEN '"de",' ELSE '' END ||
                CASE WHEN coalesce(json_extract(settings_json, '$.titles_lang_en'), 1) THEN '"en",' ELSE '' END ||
                CASE WHEN coalesce(json_extract(settings_json, '$.titles_lang_ja'), 1) THEN '"ja",' ELSE '' END,
            ',') || ']')),
        '$.titles_lang_de', '$.titles_lang_en', '$.titles_lang_ja')
WHERE json_valid(settings_json)
  AND json_type(settings_json) = 'object'
  AND json_type(settings_json, '$.titles_languages') IS NULL;

-- The IMDb pass now keeps only the languages instances ask for, and remembers which; download
-- the dataset again rather than trust a fingerprint taken without them.
UPDATE title_source_state SET etag = NULL, last_modified = NULL, wanted_hash = NULL WHERE source = 'imdb';
