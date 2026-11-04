-- Casting over plain http (docs/specs/streaming.md §27): off unless the owner turns it on, for a TV
-- on the local network that cannot trust predatarr's own certificate.
ALTER TABLE stream_settings ADD COLUMN cast_http INTEGER NOT NULL DEFAULT 0 CHECK (cast_http IN (0, 1));
