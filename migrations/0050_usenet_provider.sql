-- Usenet providers for in-browser streaming (docs/specs/streaming.md §6.4).
-- The password is sealed with the instance key (AAD `usenet_provider:<id>:password`).
CREATE TABLE usenet_provider (
    id              INTEGER PRIMARY KEY,
    name            TEXT    NOT NULL UNIQUE CHECK (length(name) BETWEEN 1 AND 64),
    host            TEXT    NOT NULL CHECK (length(host) BETWEEN 1 AND 253),
    port            INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
    username        TEXT    NOT NULL CHECK (length(username) BETWEEN 1 AND 256),
    password_enc    BLOB    NOT NULL,
    max_connections INTEGER NOT NULL CHECK (max_connections BETWEEN 1 AND 100),
    pipeline_depth  INTEGER NOT NULL DEFAULT 2 CHECK (pipeline_depth BETWEEN 1 AND 4),
    -- 0 = primary, 1 = backup.
    priority        INTEGER NOT NULL DEFAULT 0 CHECK (priority IN (0, 1)),
    enabled         INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    ca_pem          TEXT    CHECK (ca_pem IS NULL OR length(ca_pem) <= 65536),
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL
);
