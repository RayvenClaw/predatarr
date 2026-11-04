-- What the extra searches of language titles bring (language-titles spec §7.3): per instance and
-- indexer (the link), UTC day and the source of the title searched for, the extra searches run, the
-- releases they brought that the *arr's own search did not (`fresh`), those sent on after the
-- release filter (`sent`) and those the *arr then grabbed (`grabs`).
CREATE TABLE title_yield (
    instance_id INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    indexer_id  INTEGER NOT NULL REFERENCES indexer(id) ON DELETE CASCADE,
    source      TEXT    NOT NULL,
    day         INTEGER NOT NULL,
    queries     INTEGER NOT NULL DEFAULT 0,
    fresh       INTEGER NOT NULL DEFAULT 0,
    sent        INTEGER NOT NULL DEFAULT 0,
    grabs       INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (instance_id, indexer_id, source, day)
) STRICT, WITHOUT ROWID;

-- One row. `trim` (off): stop the extra searches of a source on a link whose searches over the last
-- `window_days` days never paid off (at least `min_queries` run and fewer than `min_grabs` releases
-- grabbed). `off_sources`: sources whose extra searches never run (a JSON list).
CREATE TABLE title_yield_settings (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    trim        INTEGER NOT NULL DEFAULT 0 CHECK (trim IN (0, 1)),
    min_queries INTEGER NOT NULL DEFAULT 300 CHECK (min_queries BETWEEN 20 AND 100000),
    min_grabs   INTEGER NOT NULL DEFAULT 1 CHECK (min_grabs BETWEEN 1 AND 1000),
    window_days INTEGER NOT NULL DEFAULT 30 CHECK (window_days BETWEEN 7 AND 90),
    off_sources TEXT    NOT NULL DEFAULT '[]'
) STRICT;
INSERT INTO title_yield_settings (id) VALUES (1);
