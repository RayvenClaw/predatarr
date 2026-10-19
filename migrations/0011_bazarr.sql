-- Bazarr (docs/specs/bazarr.md): the subtitle manager an *arr instance may use
-- to fetch a missing subtitle instead of searching for a whole new release.
-- One optional connection per instance. Timestamps are Unix seconds (UTC).
CREATE TABLE bazarr (
    instance_id INTEGER PRIMARY KEY REFERENCES instance(id) ON DELETE CASCADE,
    base_url    TEXT    NOT NULL,
    -- XChaCha20-Poly1305 under the key file; AAD `bazarr:<instance id>:api_key`.
    api_key_enc BLOB    NOT NULL,
    allow_http  INTEGER NOT NULL DEFAULT 0,
    version     TEXT,
    -- Error code of the last failed request, NULL after a good one.
    last_error  TEXT,
    last_ok_at  INTEGER,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
) STRICT;

-- Why the last hunt attempt on an item ended without a fix (a short code the
-- GUI explains), e.g. `bazarr_no_subtitle`.
ALTER TABLE item_hunt ADD COLUMN note TEXT;
