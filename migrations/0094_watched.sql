-- Watched marks and the library entry a position belongs to (docs/specs/streaming.md §35). `duration`
-- lets a list show progress; `library_id` ties a position to a saved NZB so the library can show a
-- Continue watching row without any name in this table.
ALTER TABLE stream_position ADD COLUMN duration INTEGER NOT NULL DEFAULT 0 CHECK (duration BETWEEN 0 AND 2592000);
ALTER TABLE stream_position ADD COLUMN watched INTEGER NOT NULL DEFAULT 0 CHECK (watched IN (0, 1));
ALTER TABLE stream_position ADD COLUMN library_id INTEGER REFERENCES nzb_library (id) ON DELETE CASCADE;

CREATE INDEX stream_position_library ON stream_position (actor, library_id, updated_at) WHERE library_id IS NOT NULL;
