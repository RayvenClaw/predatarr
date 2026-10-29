-- Targets by Sonarr series type (standard, daily, anime): an assignment row may be limited to one
-- type (NULL = all three), so anime can have another target than standard series. The item keeps
-- its series' type, read at sync; movies and unsynced episodes have none.
ALTER TABLE assignment ADD COLUMN series_type TEXT CHECK (series_type IN ('standard', 'daily', 'anime'));
ALTER TABLE item ADD COLUMN series_type TEXT CHECK (series_type IN ('standard', 'daily', 'anime'));

-- Until the next sync reads it, take the type from the library browser's copy of the series.
UPDATE item SET series_type = (
    SELECT lower(json_extract(t.detail_json, '$.series_type')) FROM library_title t
    WHERE t.instance_id = item.instance_id AND t.kind = 'series' AND t.arr_id = item.series_arr_id
      AND lower(json_extract(t.detail_json, '$.series_type')) IN ('standard', 'daily', 'anime'))
WHERE kind = 'episode';
