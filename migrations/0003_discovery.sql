-- Upcoming-anime discovery (docs/specs/anime-discovery.md §7.2).
-- Timestamps are Unix seconds (UTC).

-- One row: the global discovery settings (validated JSON).
CREATE TABLE discovery_settings (
    id            INTEGER PRIMARY KEY CHECK (id = 1),
    settings_json TEXT    NOT NULL
) STRICT;

CREATE TABLE discovery_rule (
    id              INTEGER PRIMARY KEY,
    position        INTEGER NOT NULL,
    name            TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    definition_json TEXT    NOT NULL,
    updated_at      INTEGER NOT NULL
) STRICT;

-- Normalized candidates (one AniList entry = one season or cour).
CREATE TABLE anime_candidate (
    anilist_id    INTEGER PRIMARY KEY,
    source        TEXT    NOT NULL CHECK (source IN ('anilist', 'kitsu', 'jikan')),
    payload_json  TEXT    NOT NULL,
    -- AniList FuzzyDateInt (YYYYMMDD, unknown parts 00; 0 = undated).
    start_key     INTEGER NOT NULL,
    title         TEXT    NOT NULL,
    format        TEXT    NOT NULL,
    first_seen_at INTEGER NOT NULL,
    fetched_at    INTEGER NOT NULL
) STRICT;
CREATE INDEX anime_candidate_start ON anime_candidate(start_key, anilist_id);

CREATE TABLE anime_mapping (
    anilist_id  INTEGER PRIMARY KEY,
    tvdb_id     INTEGER,
    tvdb_season INTEGER,
    via         TEXT    NOT NULL,
    confidence  TEXT    NOT NULL CHECK (confidence IN ('confirmed', 'inferred', 'conflict', 'unmapped')),
    -- Per-source answers (manual, arm, kometa, fribb, prequel).
    detail_json TEXT    NOT NULL,
    checked_at  INTEGER NOT NULL
) STRICT;
CREATE INDEX anime_mapping_tvdb ON anime_mapping(tvdb_id);

-- Mappings a user picked. They always win and survive refreshes.
CREATE TABLE anime_manual_mapping (
    anilist_id  INTEGER PRIMARY KEY,
    tvdb_id     INTEGER NOT NULL,
    tvdb_season INTEGER,
    set_by      TEXT    NOT NULL,
    set_at      INTEGER NOT NULL
) STRICT;

-- Cached AniList PREQUEL relations for the prequel walk (§5.1).
CREATE TABLE anime_relation (
    anilist_id    INTEGER PRIMARY KEY,
    prequels_json TEXT    NOT NULL,
    fetched_at    INTEGER NOT NULL
) STRICT;

-- One decision per candidate; the first matching rule owns it.
CREATE TABLE discovery_decision (
    anilist_id       INTEGER PRIMARY KEY REFERENCES anime_candidate(anilist_id) ON DELETE CASCADE,
    rule_id          INTEGER REFERENCES discovery_rule(id) ON DELETE SET NULL,
    instance_id      INTEGER REFERENCES instance(id) ON DELETE SET NULL,
    state            TEXT    NOT NULL CHECK (state IN ('pending', 'filtered_out', 'unmapped', 'expired', 'skipped',
                         'proposed', 'approved', 'adding', 'added', 'season_monitored', 'rejected', 'failed')),
    reason           TEXT,
    plan_json        TEXT,
    sonarr_series_id INTEGER,
    warnings_json    TEXT    NOT NULL DEFAULT '[]',
    trace_json       TEXT    NOT NULL DEFAULT '[]',
    -- `discover:<rule>` for automatic approvals, the user otherwise.
    decided_by       TEXT,
    -- Last Sonarr write attempt (the daily cap counts these).
    acted_at         INTEGER,
    updated_at       INTEGER NOT NULL
) STRICT;
CREATE INDEX discovery_decision_state ON discovery_decision(state, updated_at);
CREATE INDEX discovery_decision_acted ON discovery_decision(acted_at);

CREATE TABLE discovery_run (
    id          INTEGER PRIMARY KEY,
    started_at  INTEGER NOT NULL,
    finished_at INTEGER,
    source      TEXT,
    -- `ok`, `partial`, `truncated`, `failed`; NULL while running.
    outcome     TEXT,
    report_json TEXT    NOT NULL DEFAULT '{}'
) STRICT;

CREATE TABLE id_list (
    name       TEXT    PRIMARY KEY CHECK (name IN ('kometa', 'fribb')),
    etag       TEXT,
    sha256     TEXT    NOT NULL,
    entries    INTEGER NOT NULL,
    fetched_at INTEGER NOT NULL,
    -- When the content last changed (freshness warning after 30 days).
    changed_at INTEGER NOT NULL
) STRICT;
