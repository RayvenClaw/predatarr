-- Local language titles (docs/specs/language-titles.md §4). Timestamps are Unix seconds (UTC).

-- One row per movie or series of a synced instance, with the ids the proxy resolves searches by.
CREATE TABLE media_title (
    id             INTEGER PRIMARY KEY,
    instance_id    INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    kind           TEXT    NOT NULL CHECK (kind IN ('movie', 'series')),
    arr_id         INTEGER NOT NULL,
    tvdb_id        INTEGER,
    tmdb_id        INTEGER,
    imdb_id        INTEGER,
    -- The title as the *arr has it: the one a renamed release must carry.
    title          TEXT    NOT NULL,
    year           INTEGER,
    original_title TEXT,
    original_lang  TEXT,
    synced_at      INTEGER NOT NULL,
    UNIQUE (instance_id, kind, arr_id)
) STRICT;
CREATE INDEX media_title_imdb ON media_title(imdb_id) WHERE imdb_id IS NOT NULL;

-- Titles a release may carry. `manual` rows are the user's: an alias, or (blocked = 1) a block that
-- suppresses the same title from every other source. The other sources are replaced on refresh.
CREATE TABLE title_alias (
    id         INTEGER PRIMARY KEY,
    media_id   INTEGER NOT NULL REFERENCES media_title(id) ON DELETE CASCADE,
    lang       TEXT    NOT NULL DEFAULT 'de',
    region     TEXT,
    title      TEXT    NOT NULL,
    source     TEXT    NOT NULL CHECK (source IN ('arr', 'imdb', 'wikidata', 'manual')),
    role       TEXT    NOT NULL CHECK (role IN ('official', 'alternative', 'original')),
    blocked    INTEGER NOT NULL DEFAULT 0,
    fetched_at INTEGER NOT NULL
) STRICT;
CREATE UNIQUE INDEX title_alias_unique ON title_alias(media_id, lower(title), source);

-- What each source last did.
CREATE TABLE title_source_state (
    source        TEXT PRIMARY KEY CHECK (source IN ('imdb', 'wikidata')),
    etag          TEXT,
    last_modified TEXT,
    last_pass_at  INTEGER,
    last_ok_at    INTEGER,
    status        TEXT NOT NULL DEFAULT 'never',
    last_error    TEXT,
    rows_kept     INTEGER NOT NULL DEFAULT 0
) STRICT;

-- Items a source was asked about and had nothing for, so they are not asked again at once.
CREATE TABLE title_gap (
    media_id   INTEGER NOT NULL REFERENCES media_title(id) ON DELETE CASCADE,
    source     TEXT    NOT NULL,
    checked_at INTEGER NOT NULL,
    result     TEXT    NOT NULL CHECK (result IN ('none', 'error')),
    PRIMARY KEY (media_id, source)
) STRICT;

-- Per instance, indexer and UTC day (day = unix seconds / 86400).
CREATE TABLE title_stat (
    instance_id   INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    indexer_id    INTEGER NOT NULL REFERENCES indexer(id) ON DELETE CASCADE,
    day           INTEGER NOT NULL,
    expanded      INTEGER NOT NULL DEFAULT 0,
    extra_queries INTEGER NOT NULL DEFAULT 0,
    renamed       INTEGER NOT NULL DEFAULT 0,
    would_rename  INTEGER NOT NULL DEFAULT 0,
    ambiguous     INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (instance_id, indexer_id, day)
) STRICT;

-- The last would-be and real renames, for the log-mode report (kept short by the writer).
CREATE TABLE title_rename_log (
    id          INTEGER PRIMARY KEY,
    instance_id INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    media_id    INTEGER REFERENCES media_title(id) ON DELETE SET NULL,
    at          INTEGER NOT NULL,
    applied     INTEGER NOT NULL,
    original    TEXT    NOT NULL,
    renamed     TEXT    NOT NULL
) STRICT;
CREATE INDEX title_rename_log_instance ON title_rename_log(instance_id, id);
