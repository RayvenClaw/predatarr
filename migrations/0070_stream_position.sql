-- Where each principal stopped in each release (docs/specs/streaming.md §24). The key is the opaque
-- `resume_key`, a keyed digest of the release name, so this table names nothing. `seconds` = 0 says
-- "finished or started over", which has to reach the other devices too.
CREATE TABLE stream_position (
    actor TEXT NOT NULL CHECK (length(actor) BETWEEN 1 AND 300),
    resume_key TEXT NOT NULL CHECK (length(resume_key) = 64),
    seconds INTEGER NOT NULL CHECK (seconds BETWEEN 0 AND 2592000),
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (actor, resume_key)
) WITHOUT ROWID;

CREATE INDEX stream_position_age ON stream_position (actor, updated_at);
