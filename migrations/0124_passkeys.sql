-- Passkeys (WebAuthn credentials) of local users (SPEC §8.1). A public key is no secret: nothing
-- here is sealed.
CREATE TABLE passkey (
    id            INTEGER PRIMARY KEY,
    user_id       INTEGER NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    -- The authenticator's id of the credential, as it sends it at sign-in.
    credential_id BLOB    NOT NULL UNIQUE CHECK (length(credential_id) BETWEEN 1 AND 1023),
    -- COSE algorithm: -7 ES256, -8 EdDSA (Ed25519), -257 RS256.
    algorithm     INTEGER NOT NULL CHECK (algorithm IN (-7, -8, -257)),
    -- ES256: the uncompressed point; EdDSA: the key; RS256: length of n, n, e (`webauthn::PublicKey`).
    public_key    BLOB    NOT NULL CHECK (length(public_key) BETWEEN 32 AND 1040),
    -- The authenticator's signature counter at the last sign-in; 0 for one that does not count.
    sign_count    INTEGER NOT NULL DEFAULT 0 CHECK (sign_count BETWEEN 0 AND 4294967295),
    name          TEXT    NOT NULL CHECK (length(name) BETWEEN 1 AND 64),
    -- The site name the credential was made for and is only accepted under.
    rp_id         TEXT    NOT NULL CHECK (length(rp_id) BETWEEN 1 AND 253),
    -- The authenticator says the credential is kept somewhere besides the device (a synced passkey).
    backed_up     INTEGER NOT NULL DEFAULT 0 CHECK (backed_up IN (0, 1)),
    created_at    INTEGER NOT NULL,
    last_used_at  INTEGER
) STRICT;
CREATE INDEX passkey_user ON passkey(user_id);

-- Challenges that were answered, until they run out: each is good once. Only the SHA-256 is kept.
-- A challenge proves by itself that predatarr issued it (a keyed digest inside it), so nothing is
-- stored for one nobody answers.
CREATE TABLE passkey_challenge_used (
    challenge_sha256 BLOB    PRIMARY KEY,
    expires_at       INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE INDEX passkey_challenge_used_expires ON passkey_challenge_used(expires_at);
