-- Which audio languages a title can be had in (docs/specs/dub-availability.md). `season` is a
-- season number, or -1 for the whole title: a movie, or a search or release that names no season.
-- Languages are ISO 639-2/T codes. Timestamps are Unix seconds (UTC).

-- A release in this language was seen: one row per scope and language, the first one seen.
CREATE TABLE dub_seen (
    media_id INTEGER NOT NULL REFERENCES media_title(id) ON DELETE CASCADE,
    season   INTEGER NOT NULL,
    lang     TEXT    NOT NULL,
    first_at INTEGER NOT NULL,
    -- What the indexer called it, to check by hand.
    release  TEXT    NOT NULL,
    PRIMARY KEY (media_id, season, lang)
) STRICT, WITHOUT ROWID;

-- Id searches that worked: whatever they did not bring is not out there. `days` counts days, not
-- searches, so a burst or a retry never adds up.
CREATE TABLE dub_search (
    media_id INTEGER NOT NULL REFERENCES media_title(id) ON DELETE CASCADE,
    season   INTEGER NOT NULL,
    days     INTEGER NOT NULL,
    -- Days since the epoch.
    last_day INTEGER NOT NULL,
    last_at  INTEGER NOT NULL,
    PRIMARY KEY (media_id, season)
) STRICT, WITHOUT ROWID;

-- Lookups predatarr made itself, for titles no hunt ever searches: unmonitored ones above all.
CREATE TABLE dub_check (
    media_id INTEGER PRIMARY KEY REFERENCES media_title(id) ON DELETE CASCADE,
    checks   INTEGER NOT NULL,
    at       INTEGER NOT NULL
) STRICT;

-- What a person said, over everything the evidence says.
CREATE TABLE dub_override (
    media_id  INTEGER NOT NULL REFERENCES media_title(id) ON DELETE CASCADE,
    season    INTEGER NOT NULL,
    lang      TEXT    NOT NULL,
    available INTEGER NOT NULL CHECK (available IN (0, 1)),
    set_at    INTEGER NOT NULL,
    PRIMARY KEY (media_id, season, lang)
) STRICT, WITHOUT ROWID;
