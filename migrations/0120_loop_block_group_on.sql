-- The group block of upgrade loops (indexer-proxy spec §5.10, SPEC §5.4) is on for every instance
-- from now on, not only for ones added after it was built: an instance that existed kept looping on
-- the same group's releases, three downloads per episode, and nothing said the setting was the cure.
-- The setting stays, so it can be switched off again.
UPDATE instance SET settings_json = json_set(settings_json, '$.loop_block_group', json('true'))
WHERE json_valid(settings_json);

-- The items that are loops already get their block now; the cycle only makes one when an item
-- becomes a loop. Same rule as `hunt::loops::blocked_group`: the group at least two of the counted
-- imports came from, and more than half of them, for the movie or the episode's series, for the
-- instance's `loop_block_days`.
INSERT INTO group_block (instance_id, kind, arr_id, release_group, item_id, imports, created_at, expires_at)
SELECT i.instance_id,
       CASE i.kind WHEN 'movie' THEN 'movie' ELSE 'series' END,
       CASE i.kind WHEN 'movie' THEN i.arr_id ELSE i.series_arr_id END,
       c.grp, i.id, c.total, unixepoch(),
       unixepoch() + 86400 * MAX(1, MIN(365, COALESCE(CAST(json_extract(n.settings_json, '$.loop_block_days') AS INTEGER), 30)))
FROM (
    SELECT item_id, grp, COUNT(*) AS imports, total FROM (
        SELECT g.item_id,
               CASE WHEN length(trim(g.release_group)) BETWEEN 1 AND 64 THEN lower(trim(g.release_group)) END AS grp,
               COUNT(*) OVER (PARTITION BY g.item_id) AS total
        FROM grab g
        JOIN item_hunt h ON h.item_id = g.item_id AND h.state = 'looping'
        JOIN item_outcome o ON o.item_id = g.item_id AND o.closed_at IS NULL
        WHERE g.result = 'no_fix' AND g.grabbed_at >= o.opened_at AND g.finished_at > COALESCE(h.loop_since, -1)
    )
    WHERE grp IS NOT NULL
    GROUP BY item_id, grp
) c
JOIN item i ON i.id = c.item_id
JOIN instance n ON n.id = i.instance_id
WHERE c.imports >= 2 AND c.imports * 2 > c.total AND (i.kind = 'movie' OR i.series_arr_id IS NOT NULL)
ON CONFLICT (instance_id, kind, arr_id, release_group) DO UPDATE SET expires_at = excluded.expires_at;
