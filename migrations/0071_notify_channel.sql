-- Where predatarr sends notifications (docs/specs/notifications.md). The address, token, password
-- and recipients are sealed in `config_enc` (AAD `notify_channel:<id>`); `summary` is the part the
-- GUI may show. A channel's proxy cannot be deleted from under it: no silent direct route.
CREATE TABLE notify_channel (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE CHECK (length(name) BETWEEN 1 AND 64),
    kind TEXT NOT NULL CHECK (kind IN ('ntfy', 'webhook', 'email')),
    config_enc BLOB NOT NULL,
    summary TEXT NOT NULL CHECK (length(summary) <= 300),
    events TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(events)),
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    allow_http INTEGER NOT NULL DEFAULT 0 CHECK (allow_http IN (0, 1)),
    proxy_id INTEGER REFERENCES proxy_server (id) ON DELETE RESTRICT,
    last_sent_at INTEGER,
    last_error TEXT,
    last_error_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX notify_channel_proxy ON notify_channel (proxy_id);
