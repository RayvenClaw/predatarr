-- The movies and episodes the *arr is downloading right now, as the last hunt cycle read its queue
-- (docs/SPEC.md §5.2): an automatic search skips them, since the grab is already under way.
CREATE TABLE queue_item (
    instance_id INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    kind        TEXT    NOT NULL CHECK (kind IN ('movie', 'episode')),
    arr_id      INTEGER NOT NULL,
    seen_at     INTEGER NOT NULL,
    PRIMARY KEY (instance_id, kind, arr_id)
) STRICT, WITHOUT ROWID;
