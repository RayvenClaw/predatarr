-- What the proxy noticed about dubs was filed under the season a release or search names. Where Sonarr
-- searches a series by other numbers than its own (item.search_numbers) that is the scene's season, not
-- Sonarr's, so what is stored for those series may be about another season: forget it and learn it again
-- (docs/specs/dub-availability.md §3). The searches of the whole title go too, as releases they did bring
-- were filed wrongly or dropped. A person's marks stay.
CREATE TEMP TABLE scene_media AS
    SELECT m.id FROM media_title m
    WHERE m.kind = 'series' AND EXISTS (
        SELECT 1 FROM item i
        WHERE i.instance_id = m.instance_id AND i.kind = 'episode' AND i.series_arr_id = m.arr_id
          AND i.search_numbers IS NOT NULL);
DELETE FROM dub_seen WHERE season >= 0 AND media_id IN (SELECT id FROM scene_media);
DELETE FROM dub_search WHERE media_id IN (SELECT id FROM scene_media);
DELETE FROM dub_refusal WHERE media_id IN (SELECT id FROM scene_media);
DELETE FROM dub_check WHERE media_id IN (SELECT id FROM scene_media);
DROP TABLE scene_media;

-- The numbers can change later, or be read for the first time after an update from an older version. Then
-- only what can hold a hunt back is forgotten: a language seen for the wrong season costs a few searches.
CREATE TRIGGER dub_search_numbers_changed AFTER UPDATE OF search_numbers ON item
WHEN new.kind = 'episode' AND old.search_numbers IS NOT new.search_numbers BEGIN
    DELETE FROM dub_search WHERE media_id IN (SELECT id FROM media_title
        WHERE instance_id = new.instance_id AND kind = 'series' AND arr_id = new.series_arr_id);
    DELETE FROM dub_refusal WHERE media_id IN (SELECT id FROM media_title
        WHERE instance_id = new.instance_id AND kind = 'series' AND arr_id = new.series_arr_id);
    DELETE FROM dub_check WHERE media_id IN (SELECT id FROM media_title
        WHERE instance_id = new.instance_id AND kind = 'series' AND arr_id = new.series_arr_id);
END;
