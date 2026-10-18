-- Users, sessions, API keys and the audit log (SPEC §7.3, §8.1).
-- Timestamps are Unix seconds (UTC).

CREATE TABLE "user" (
    id            INTEGER PRIMARY KEY,
    username      TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    password_hash TEXT    NOT NULL,
    created_at    INTEGER NOT NULL
) STRICT;

-- Only the SHA-256 of the token is stored. `id` is a public handle so the UI
-- can list and revoke sessions without ever seeing a token hash.
CREATE TABLE session (
    id           INTEGER PRIMARY KEY,
    token_sha256 BLOB    NOT NULL UNIQUE,
    user_id      INTEGER NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    created_at   INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL,
    expires_at   INTEGER NOT NULL
) STRICT;
CREATE INDEX session_user_id ON session(user_id);

CREATE TABLE api_key (
    id           INTEGER PRIMARY KEY,
    name         TEXT    NOT NULL,
    key_sha256   BLOB    NOT NULL,
    created_at   INTEGER NOT NULL,
    last_used_at INTEGER
) STRICT;

CREATE TABLE audit (
    id          INTEGER PRIMARY KEY,
    at          INTEGER NOT NULL,
    actor       TEXT    NOT NULL,
    action      TEXT    NOT NULL,
    target      TEXT,
    detail_json TEXT    NOT NULL DEFAULT '{}'
) STRICT;
CREATE INDEX audit_at ON audit(at);
