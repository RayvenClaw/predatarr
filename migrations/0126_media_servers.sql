-- Media servers (Jellyfin, Emby, Plex) told to look at a title again after an import replaced its
-- file (docs/specs/media-servers.md). The address and token are sealed together in `config_enc`
-- (AAD `media_server:<id>`); `summary` is the host, the only part the GUI shows.
CREATE TABLE media_server (
    id            INTEGER PRIMARY KEY,
    name          TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    kind          TEXT    NOT NULL CHECK (kind IN ('jellyfin', 'emby', 'plex')),
    config_enc    BLOB    NOT NULL,
    summary       TEXT    NOT NULL,
    enabled       INTEGER NOT NULL DEFAULT 1,
    allow_http    INTEGER NOT NULL DEFAULT 0,
    -- Titles it was told to refresh, and titles it did not know (not in its libraries).
    refreshed     INTEGER NOT NULL DEFAULT 0,
    not_found     INTEGER NOT NULL DEFAULT 0,
    last_ok_at    INTEGER,
    last_error    TEXT,
    last_error_at INTEGER,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
) STRICT;
