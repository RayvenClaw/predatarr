-- Instances, targets, the synced library and its findings (SPEC §7.3).
-- Timestamps are Unix seconds (UTC).

CREATE TABLE instance (
    id            INTEGER PRIMARY KEY,
    kind          TEXT    NOT NULL CHECK (kind IN ('radarr', 'sonarr')),
    name          TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    base_url      TEXT    NOT NULL,
    -- XChaCha20-Poly1305 under the key file; AAD `instance:<id>:api_key`.
    api_key_enc   BLOB    NOT NULL,
    allow_http    INTEGER NOT NULL DEFAULT 0,
    enabled       INTEGER NOT NULL DEFAULT 1,
    settings_json TEXT    NOT NULL,
    -- `auth_failed` or `user`; NULL while running.
    paused_reason TEXT,
    version       TEXT,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
) STRICT;

CREATE TABLE target (
    id              INTEGER PRIMARY KEY,
    name            TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    definition_json TEXT    NOT NULL,
    updated_at      INTEGER NOT NULL
) STRICT;

-- Per instance: ordered `*arr tag → target` overrides plus one default
-- (arr_tag_id NULL). target_id NULL means `exclude`.
CREATE TABLE assignment (
    instance_id INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    position    INTEGER NOT NULL,
    arr_tag_id  INTEGER,
    target_id   INTEGER REFERENCES target(id) ON DELETE RESTRICT,
    PRIMARY KEY (instance_id, position)
) STRICT;
CREATE INDEX assignment_target ON assignment(target_id);

CREATE TABLE item (
    id                 INTEGER PRIMARY KEY,
    instance_id        INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    kind               TEXT    NOT NULL CHECK (kind IN ('movie', 'episode')),
    arr_id             INTEGER NOT NULL,
    series_arr_id      INTEGER,
    season             INTEGER,
    episode            INTEGER,
    title              TEXT    NOT NULL,
    episode_title      TEXT,
    year               INTEGER,
    sort_title         TEXT    NOT NULL,
    monitored          INTEGER NOT NULL,
    available          INTEGER NOT NULL,
    quality_profile_id INTEGER,
    original_lang      TEXT,
    original_lang_raw  TEXT,
    tags_json          TEXT    NOT NULL DEFAULT '[]',
    file_json          TEXT,
    poster_path        TEXT,
    added_at           INTEGER,
    air_date           INTEGER,
    -- Denormalized for filtering: ",deu,eng," (empty when unknown).
    audio_langs        TEXT    NOT NULL DEFAULT '',
    sub_langs          TEXT    NOT NULL DEFAULT '',
    quality_name       TEXT,
    synced_at          INTEGER NOT NULL,
    UNIQUE (instance_id, kind, arr_id)
) STRICT;
CREATE INDEX item_sort ON item(sort_title, season, episode, id);
CREATE INDEX item_series ON item(instance_id, series_arr_id, season);

CREATE TABLE finding (
    item_id        INTEGER PRIMARY KEY REFERENCES item(id) ON DELETE CASCADE,
    target_id      INTEGER,
    status         TEXT    NOT NULL,
    -- Bitmask: missing 1, quality 2, audio 4, subtitle 8.
    kinds          INTEGER NOT NULL,
    inferred       INTEGER NOT NULL,
    blocked_reason TEXT,
    warnings_json  TEXT    NOT NULL DEFAULT '[]',
    -- The evaluation trace is not stored: it is recomputed per item on demand
    -- (200 000 traces are ~100 MB of JSON and half the evaluation budget).
    evaluated_at   INTEGER NOT NULL
) STRICT;
CREATE INDEX finding_status ON finding(status, kinds);

CREATE TABLE item_hunt (
    item_id          INTEGER PRIMARY KEY REFERENCES item(id) ON DELETE CASCADE,
    state            TEXT    NOT NULL DEFAULT 'idle',
    attempts         INTEGER NOT NULL DEFAULT 0,
    last_searched_at INTEGER,
    cooldown_until   INTEGER,
    ignored_until    INTEGER,
    ignore_reason    TEXT
) STRICT;

-- *arr metadata the preflight and the UI need (profiles, formats, tags…).
CREATE TABLE arr_cache (
    instance_id         INTEGER PRIMARY KEY REFERENCES instance(id) ON DELETE CASCADE,
    languages_json      TEXT    NOT NULL,
    profiles_json       TEXT    NOT NULL,
    custom_formats_json TEXT    NOT NULL,
    tags_json           TEXT    NOT NULL,
    media_mgmt_json     TEXT    NOT NULL,
    fetched_at          INTEGER NOT NULL
) STRICT;

CREATE TABLE checkpoint (
    instance_id       INTEGER PRIMARY KEY REFERENCES instance(id) ON DELETE CASCADE,
    history_since     INTEGER,
    last_full_sync_at INTEGER,
    last_sync_ok      INTEGER,
    last_sync_error   TEXT,
    last_sync_report  TEXT
) STRICT;
