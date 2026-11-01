-- Two-factor sign-in: TOTP and recovery codes (SPEC §8.1).

-- The TOTP secret, sealed under the instance key (AAD `user_totp:<user id>`). `enabled_at` stays
-- NULL until the user has proved the app works; a row without it changes nothing at sign-in.
CREATE TABLE user_totp (
    user_id      INTEGER PRIMARY KEY REFERENCES "user"(id) ON DELETE CASCADE,
    secret       BLOB    NOT NULL,
    created_at   INTEGER NOT NULL,
    enabled_at   INTEGER,
    -- The newest time step a code was accepted for. No code is accepted twice.
    last_step    INTEGER NOT NULL DEFAULT 0,
    -- Wrong codes in a row for the account, from any address, and the lockout they lead to.
    failed       INTEGER NOT NULL DEFAULT 0,
    locked_until INTEGER NOT NULL DEFAULT 0
) STRICT;

-- One row per unused recovery code: a keyed digest, never the code. Using one deletes it.
CREATE TABLE user_recovery_code (
    id       INTEGER PRIMARY KEY,
    user_id  INTEGER NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    code_tag TEXT    NOT NULL
) STRICT;
CREATE INDEX user_recovery_code_user ON user_recovery_code (user_id);

-- A password that was right, waiting for its second factor. Only the SHA-256 of the token is
-- stored, as for sessions, and it is good for one sign-in within minutes.
CREATE TABLE login_challenge (
    token_sha256 BLOB    PRIMARY KEY,
    user_id      INTEGER NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    expires_at   INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE INDEX login_challenge_expires ON login_challenge (expires_at);
