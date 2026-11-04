-- Warnings and errors kept across restarts (the in-memory ring holds the rest). `id` orders the rows;
-- `ts` is Unix milliseconds. Text is scrubbed of credentials before it is written.
CREATE TABLE log_stored (
    id          INTEGER PRIMARY KEY,
    ts          INTEGER NOT NULL,
    level       TEXT    NOT NULL,
    target      TEXT    NOT NULL,
    message     TEXT    NOT NULL,
    fields_json TEXT    NOT NULL DEFAULT '{}'
) STRICT;
CREATE INDEX log_stored_ts ON log_stored (ts);
