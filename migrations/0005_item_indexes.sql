-- Indexes for GET /items at 200 000 items (SPEC §7.7: p95 ≤ 50 ms).

-- The `added` sorts order by added_at directly (no COALESCE), so an index
-- can serve them; unknown dates are stored as 0.
UPDATE item SET added_at = 0 WHERE added_at IS NULL;
CREATE INDEX item_added ON item(added_at, id);

-- `?series=` filters without an instance.
CREATE INDEX item_series_episode ON item(series_arr_id, season, episode);

-- Substring title search (`?q=`) through a trigram index instead of a
-- full-table LIKE scan. External content: the text lives in `item`.
CREATE VIRTUAL TABLE item_fts USING fts5(
    title, episode_title, content = 'item', content_rowid = 'id', tokenize = 'trigram'
);
INSERT INTO item_fts(rowid, title, episode_title) SELECT id, title, episode_title FROM item;

CREATE TRIGGER item_fts_insert AFTER INSERT ON item BEGIN
    INSERT INTO item_fts(rowid, title, episode_title) VALUES (new.id, new.title, new.episode_title);
END;
CREATE TRIGGER item_fts_delete AFTER DELETE ON item BEGIN
    INSERT INTO item_fts(item_fts, rowid, title, episode_title) VALUES ('delete', old.id, old.title, old.episode_title);
END;
-- Syncs rewrite every row; only real title changes touch the index.
CREATE TRIGGER item_fts_update AFTER UPDATE OF title, episode_title ON item
WHEN old.title IS NOT new.title OR old.episode_title IS NOT new.episode_title BEGIN
    INSERT INTO item_fts(item_fts, rowid, title, episode_title) VALUES ('delete', old.id, old.title, old.episode_title);
    INSERT INTO item_fts(rowid, title, episode_title) VALUES (new.id, new.title, new.episode_title);
END;
