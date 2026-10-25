-- *arr settings predatarr manages (docs/specs/arr-settings.md). `arr_change` keeps what a field of
-- the user's held before predatarr changed it, so switching the feature off can put it back when
-- nobody changed it since. `arr_formats` is the state of the language formats
-- (docs/specs/arr-language-formats.md).
CREATE TABLE arr_change (
    instance_id INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    -- `profile:<id>`, `mediamanagement`, `delayprofile:<id>`.
    object      TEXT    NOT NULL,
    -- `cutoffFormatScore`, `upgradeAllowed`, `language`, …
    field       TEXT    NOT NULL,
    -- `formats`, `extra_files`, `delay`.
    feature     TEXT    NOT NULL,
    before_json TEXT    NOT NULL,
    after_json  TEXT    NOT NULL,
    changed_at  INTEGER NOT NULL,
    PRIMARY KEY (instance_id, object, field)
) STRICT;

CREATE TABLE arr_formats (
    instance_id     INTEGER PRIMARY KEY REFERENCES instance(id) ON DELETE CASCADE,
    last_applied_at INTEGER,
    -- What the last apply did, as JSON: {created, deleted, profiles}.
    last_result     TEXT,
    last_error      TEXT,
    updated_at      INTEGER NOT NULL
) STRICT;
