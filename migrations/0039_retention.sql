-- One row: how long each kind of record is kept (validated JSON, `retention::Retention`). No row
-- = the defaults, which are the retention predatarr had before this was a setting.
CREATE TABLE retention_settings (
    id            INTEGER PRIMARY KEY CHECK (id = 1),
    settings_json TEXT    NOT NULL
) STRICT;
