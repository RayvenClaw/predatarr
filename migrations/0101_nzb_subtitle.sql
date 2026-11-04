-- Subtitle files the viewer saved with a library entry (docs/specs/streaming.md §38). The file is
-- sealed with the secret key like the entry's NZB; its name is not kept (it often names the film),
-- only the language it was guessed to be in. They go with their entry.
CREATE TABLE nzb_subtitle (
    id         INTEGER PRIMARY KEY,
    entry_id   INTEGER NOT NULL REFERENCES nzb_library (id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    language   TEXT    NOT NULL CHECK (length(language) = 3),
    forced     INTEGER NOT NULL DEFAULT 0 CHECK (forced IN (0, 1)),
    bytes      INTEGER NOT NULL CHECK (bytes >= 0),
    body_enc   BLOB    NOT NULL
) STRICT;
CREATE INDEX nzb_subtitle_entry ON nzb_subtitle (entry_id);
