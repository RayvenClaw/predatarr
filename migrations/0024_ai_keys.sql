-- Read-only keys for AI agents (`/api/v1/ai`). A separate table from `api_key`: these keys
-- never open the regular API, and the regular keys never open the AI one. Only the SHA-256
-- of the secret is stored.
CREATE TABLE ai_key (
    id           INTEGER PRIMARY KEY,
    name         TEXT    NOT NULL,
    key_sha256   BLOB    NOT NULL,
    created_at   INTEGER NOT NULL,
    last_used_at INTEGER
) STRICT;
