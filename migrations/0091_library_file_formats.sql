-- What the format counts need of every file (docs/specs/library-browser.md §7): the raw values the
-- *arr's media info gave, in columns, so counting them is one pass over a covering index instead of
-- parsing 56 000 JSON documents. The sync writes them with the file; this fills the rows it has
-- already stored, the way `media::formats` would (lowercase codec and container, the *arr's own
-- dynamic range text, NULL where the *arr gave none).
ALTER TABLE library_file ADD COLUMN video_codec TEXT;
ALTER TABLE library_file ADD COLUMN dynamic_range TEXT;
ALTER TABLE library_file ADD COLUMN resolution INTEGER;
ALTER TABLE library_file ADD COLUMN audio_codec TEXT;
ALTER TABLE library_file ADD COLUMN container TEXT;

UPDATE library_file SET
  video_codec   = NULLIF(lower(trim(json_extract(detail_json, '$.video_codec'))), ''),
  dynamic_range = trim(json_extract(detail_json, '$.video_dynamic_range')),
  resolution    = NULLIF(json_extract(detail_json, '$.resolution'), 0),
  audio_codec   = NULLIF(lower(trim(json_extract(detail_json, '$.audio_codec'))), ''),
  container     = (SELECT CASE WHEN instr(f, '.') > 0 AND e <> '' AND length(e) <= 5 AND e NOT GLOB '*[^a-z0-9]*' THEN e END
                   FROM (SELECT f, lower(replace(f, rtrim(f, replace(f, '.', '')), '')) AS e
                         FROM (SELECT replace(p, rtrim(p, replace(p, '/', '')), '') AS f
                               FROM (SELECT replace(json_extract(detail_json, '$.relative_path'), char(92), '/') AS p))));

-- Covers every column the counts read: `GROUP BY` runs on the index alone.
CREATE INDEX library_file_formats ON library_file(instance_id, video_codec, dynamic_range, resolution, audio_codec, container);
