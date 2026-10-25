-- Webhook (docs/specs/arr-webhook.md): one `Webhook (predatarr)` connection per instance that
-- tells predatarr when something happened in the *arr. The address it calls stays in
-- `indexer_sync.proxy_url`.
CREATE TABLE arr_webhook (
    instance_id         INTEGER PRIMARY KEY REFERENCES instance(id) ON DELETE CASCADE,
    -- `off` writes nothing and denies every call; `on` keeps the entry in the *arr.
    level               TEXT    NOT NULL DEFAULT 'off' CHECK (level IN ('off', 'on')),
    -- The Basic-auth password the *arr sends (AAD `hooksecret:<instance id>`).
    secret_enc          BLOB,
    -- A rotated secret while it is pushed (AAD `hooksecret:<instance id>:pending`).
    pending_secret_enc  BLOB,
    rotated_at          INTEGER,
    arr_notification_id INTEGER,
    -- SHA-256 (hex) of what was last pushed, without the secret; the secret's version is part of it.
    pushed_hash         TEXT,
    last_synced_at      INTEGER,
    last_sync_error     TEXT,
    last_event_at       INTEGER,
    last_event_type     TEXT,
    last_test_at        INTEGER,
    events_received     INTEGER NOT NULL DEFAULT 0,
    events_ignored      INTEGER NOT NULL DEFAULT 0,
    updated_at          INTEGER NOT NULL
) STRICT;
