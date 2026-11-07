-- The last four tables that were not STRICT are rebuilt as STRICT (SPEC §7.3): a value
-- of the wrong type is refused instead of stored as whatever it was. Columns, their order, checks,
-- keys and indexes stay as they were. No table references these four, so dropping the old ones
-- cascades nothing; a row whose value does not fit its column fails the copy and with it the whole
-- migration, which leaves the database as it was.

CREATE TABLE usenet_provider_strict (
    id               INTEGER PRIMARY KEY,
    name             TEXT    NOT NULL UNIQUE CHECK (length(name) BETWEEN 1 AND 64),
    host             TEXT    NOT NULL CHECK (length(host) BETWEEN 1 AND 253),
    port             INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
    username         TEXT    NOT NULL CHECK (length(username) BETWEEN 1 AND 256),
    -- Sealed with the instance key (AAD `usenet_provider:<id>:password`).
    password_enc     BLOB    NOT NULL,
    max_connections  INTEGER NOT NULL CHECK (max_connections BETWEEN 1 AND 100),
    pipeline_depth   INTEGER NOT NULL DEFAULT 2 CHECK (pipeline_depth BETWEEN 1 AND 4),
    -- 0 = primary, 1 = backup.
    priority         INTEGER NOT NULL DEFAULT 0 CHECK (priority IN (0, 1)),
    enabled          INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    ca_pem           TEXT    CHECK (ca_pem IS NULL OR length(ca_pem) <= 65536),
    created_at       INTEGER NOT NULL,
    updated_at       INTEGER NOT NULL,
    quota_gb         INTEGER NOT NULL DEFAULT 0 CHECK (quota_gb BETWEEN 0 AND 1000000),
    quota_days       INTEGER NOT NULL DEFAULT 30 CHECK (quota_days BETWEEN 1 AND 366),
    quota_used_bytes INTEGER NOT NULL DEFAULT 0 CHECK (quota_used_bytes >= 0),
    quota_started    INTEGER NOT NULL DEFAULT 0,
    retention_days   INTEGER NOT NULL DEFAULT 0 CHECK (retention_days BETWEEN 0 AND 20000)
) STRICT;

INSERT INTO usenet_provider_strict (id, name, host, port, username, password_enc, max_connections,
    pipeline_depth, priority, enabled, ca_pem, created_at, updated_at, quota_gb, quota_days, quota_used_bytes,
    quota_started, retention_days)
SELECT id, name, host, port, username, password_enc, max_connections, pipeline_depth, priority, enabled,
    ca_pem, created_at, updated_at, quota_gb, quota_days, quota_used_bytes, quota_started, retention_days
FROM usenet_provider;
DROP TABLE usenet_provider;
ALTER TABLE usenet_provider_strict RENAME TO usenet_provider;

CREATE TABLE stream_position_strict (
    actor      TEXT    NOT NULL CHECK (length(actor) BETWEEN 1 AND 300),
    resume_key TEXT    NOT NULL CHECK (length(resume_key) = 64),
    seconds    INTEGER NOT NULL CHECK (seconds BETWEEN 0 AND 2592000),
    updated_at INTEGER NOT NULL,
    duration   INTEGER NOT NULL DEFAULT 0 CHECK (duration BETWEEN 0 AND 2592000),
    watched    INTEGER NOT NULL DEFAULT 0 CHECK (watched IN (0, 1)),
    library_id INTEGER REFERENCES nzb_library (id) ON DELETE CASCADE,
    PRIMARY KEY (actor, resume_key)
) STRICT, WITHOUT ROWID;

INSERT INTO stream_position_strict (actor, resume_key, seconds, updated_at, duration, watched, library_id)
SELECT actor, resume_key, seconds, updated_at, duration, watched, library_id FROM stream_position;
DROP TABLE stream_position;
ALTER TABLE stream_position_strict RENAME TO stream_position;
CREATE INDEX stream_position_age ON stream_position (actor, updated_at);
CREATE INDEX stream_position_library ON stream_position (actor, library_id, updated_at) WHERE library_id IS NOT NULL;
CREATE INDEX stream_position_library_fk ON stream_position (library_id);

CREATE TABLE notify_channel_strict (
    id            INTEGER PRIMARY KEY,
    name          TEXT    NOT NULL UNIQUE CHECK (length(name) BETWEEN 1 AND 64),
    kind          TEXT    NOT NULL CHECK (kind IN ('ntfy', 'webhook', 'email')),
    -- Address, token, password and recipients, sealed (AAD `notify_channel:<id>`).
    config_enc    BLOB    NOT NULL,
    summary       TEXT    NOT NULL CHECK (length(summary) <= 300),
    events        TEXT    NOT NULL DEFAULT '[]' CHECK (json_valid(events)),
    enabled       INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    allow_http    INTEGER NOT NULL DEFAULT 0 CHECK (allow_http IN (0, 1)),
    proxy_id      INTEGER REFERENCES proxy_server (id) ON DELETE RESTRICT,
    last_sent_at  INTEGER,
    last_error    TEXT,
    last_error_at INTEGER,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
) STRICT;

INSERT INTO notify_channel_strict (id, name, kind, config_enc, summary, events, enabled, allow_http, proxy_id,
    last_sent_at, last_error, last_error_at, created_at, updated_at)
SELECT id, name, kind, config_enc, summary, events, enabled, allow_http, proxy_id, last_sent_at, last_error,
    last_error_at, created_at, updated_at
FROM notify_channel;
DROP TABLE notify_channel;
ALTER TABLE notify_channel_strict RENAME TO notify_channel;
CREATE INDEX notify_channel_proxy ON notify_channel (proxy_id);

CREATE TABLE download_client_strict (
    id            INTEGER PRIMARY KEY,
    name          TEXT    NOT NULL UNIQUE CHECK (length(name) BETWEEN 1 AND 64),
    kind          TEXT    NOT NULL CHECK (kind IN ('sabnzbd', 'nzbget')),
    base_url      TEXT    NOT NULL CHECK (length(base_url) <= 512),
    allow_http    INTEGER NOT NULL DEFAULT 0 CHECK (allow_http IN (0, 1)),
    username      TEXT    CHECK (username IS NULL OR length(username) <= 128),
    -- The API key (SABnzbd) or password (NZBGet), sealed (AAD `download_client:<id>`).
    secret_enc    BLOB    NOT NULL,
    category      TEXT    CHECK (category IS NULL OR length(category) <= 64),
    proxy_id      INTEGER REFERENCES proxy_server (id) ON DELETE RESTRICT,
    enabled       INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    last_sent_at  INTEGER,
    last_error    TEXT,
    last_error_at INTEGER,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
) STRICT;

INSERT INTO download_client_strict (id, name, kind, base_url, allow_http, username, secret_enc, category,
    proxy_id, enabled, last_sent_at, last_error, last_error_at, created_at, updated_at)
SELECT id, name, kind, base_url, allow_http, username, secret_enc, category, proxy_id, enabled, last_sent_at,
    last_error, last_error_at, created_at, updated_at
FROM download_client;
DROP TABLE download_client;
ALTER TABLE download_client_strict RENAME TO download_client;
CREATE INDEX download_client_proxy ON download_client (proxy_id);
