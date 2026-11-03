-- A movie's or series' original language as a person set it (SPEC §4.4), for when the *arr reports
-- it wrong or as Unknown. Never written to the *arr; every sync lays it over what the *arr says, so
-- `item.original_lang` is the language in force and `item.original_lang_raw` stays the *arr's.
CREATE TABLE title_original (
    instance_id   INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    kind          TEXT    NOT NULL CHECK (kind IN ('movie', 'series')),
    arr_id        INTEGER NOT NULL,
    original_lang TEXT    NOT NULL,
    updated_at    INTEGER NOT NULL,
    PRIMARY KEY (instance_id, kind, arr_id)
) STRICT, WITHOUT ROWID;
