-- The language of audio tracks that carry no language tag, as a person set it for a movie, a series or
-- one season (SPEC §4.4.1). Never written to the *arr; every sync lays it over the file evidence
-- (`item.file_json`), where such a track is marked `declared`.
CREATE TABLE title_audio (
    instance_id INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    kind        TEXT    NOT NULL CHECK (kind IN ('movie', 'series')),
    arr_id      INTEGER NOT NULL,
    -- -1: the whole title; a season's own row wins.
    season      INTEGER NOT NULL DEFAULT -1 CHECK (season >= -1),
    lang        TEXT    NOT NULL,
    updated_at  INTEGER NOT NULL,
    PRIMARY KEY (instance_id, kind, arr_id, season)
) STRICT, WITHOUT ROWID;
