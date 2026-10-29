-- The library browser (docs/specs/library-browser.md): one row per movie or series and one per
-- media file, as the sync and the single-title refetch last read them from the *arr. A row is
-- written only when it reads different from the stored one. Timestamps are Unix seconds (UTC).

CREATE TABLE library_title (
    id                 INTEGER PRIMARY KEY,
    instance_id        INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    kind               TEXT    NOT NULL CHECK (kind IN ('movie', 'series')),
    arr_id             INTEGER NOT NULL,
    title              TEXT    NOT NULL,
    sort_title         TEXT    NOT NULL,
    year               INTEGER,
    monitored          INTEGER NOT NULL,
    -- Radarr: tba, announced, inCinemas, released, deleted. Sonarr: continuing, ended, upcoming.
    status             TEXT,
    -- Lowercase, for filtering: ",action,drama," (empty when none).
    genres             TEXT    NOT NULL DEFAULT '',
    quality_profile_id INTEGER,
    size_on_disk       INTEGER NOT NULL DEFAULT 0,
    -- Files on disk, and how many the *arr wants (a monitored movie 1; a series its monitored
    -- episodes that aired or have a file, as Sonarr's progress bar counts them).
    file_count         INTEGER NOT NULL DEFAULT 0,
    wanted_count       INTEGER NOT NULL DEFAULT 0,
    -- 0–10, the first of IMDb, TMDb, Sonarr's own.
    rating             REAL,
    -- A movie's first release (cinema, digital, physical); a series' first air date.
    released_at        INTEGER,
    added_at           INTEGER,
    -- `[{"type":"poster","path":"/MediaCover/1/poster.jpg","version":"638…"}]`
    images_json        TEXT    NOT NULL DEFAULT '[]',
    -- Everything else the detail page shows (overview, ids, seasons, ratings, …).
    detail_json        TEXT    NOT NULL,
    -- When the row last changed.
    synced_at          INTEGER NOT NULL,
    -- When this one title was last read on its own (opened in the browser, a webhook), if ever.
    refreshed_at       INTEGER,
    UNIQUE (instance_id, kind, arr_id)
) STRICT;
CREATE INDEX library_title_sort ON library_title(sort_title, id);

CREATE TABLE library_file (
    id           INTEGER PRIMARY KEY,
    instance_id  INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    -- Of the movie or series the file belongs to.
    kind         TEXT    NOT NULL CHECK (kind IN ('movie', 'series')),
    title_arr_id INTEGER NOT NULL,
    -- The *arr's movie file or episode file id.
    arr_id       INTEGER NOT NULL,
    detail_json  TEXT    NOT NULL,
    synced_at    INTEGER NOT NULL,
    UNIQUE (instance_id, kind, arr_id)
) STRICT;
CREATE INDEX library_file_title ON library_file(instance_id, kind, title_arr_id);
