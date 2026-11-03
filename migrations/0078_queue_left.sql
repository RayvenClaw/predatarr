-- Downloads a person chose to leave alone in the *arr queue (docs/specs/queue-automation.md §5.7):
-- they no longer count toward the hunt's queue gate. A row goes once its download leaves the queue.
CREATE TABLE queue_left (
    instance_id INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    group_key   TEXT    NOT NULL,
    left_at     INTEGER NOT NULL,
    PRIMARY KEY (instance_id, group_key)
) STRICT, WITHOUT ROWID;
