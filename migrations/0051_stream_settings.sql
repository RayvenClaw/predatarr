-- One row: how streaming behaves (docs/specs/streaming.md §17.4). `convert_video` = play MPEG-4 part 2
-- (XviD, DivX) by converting it to H.264 on the server; off refuses those files by name, as before.
CREATE TABLE stream_settings (
    id            INTEGER PRIMARY KEY CHECK (id = 1),
    convert_video INTEGER NOT NULL DEFAULT 1 CHECK (convert_video IN (0, 1))
) STRICT;
INSERT INTO stream_settings (id, convert_video) VALUES (1, 1);
