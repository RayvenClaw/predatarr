-- What the Storage page needs of every file (docs/specs/storage.md): size, quality and length in
-- columns, so adding them up is one pass over a covering index instead of parsing every file's JSON.
-- The sync writes them with the file (`media::storage::seconds` reads the length); this fills the rows
-- already stored the same way: `H:MM:SS` or `M:SS`, NULL for anything else, under a minute or over two days.
ALTER TABLE library_file ADD COLUMN size INTEGER NOT NULL DEFAULT 0;
ALTER TABLE library_file ADD COLUMN quality TEXT;
ALTER TABLE library_file ADD COLUMN run_seconds INTEGER;

UPDATE library_file SET
  size = max(0, CAST(coalesce(json_extract(detail_json, '$.size'), 0) AS INTEGER)),
  quality = NULLIF(json_extract(detail_json, '$.quality'), ''),
  run_seconds = (
    SELECT CASE WHEN s BETWEEN 60 AND 172800 THEN s END
    FROM (SELECT CASE
            WHEN r GLOB '[0-9]:[0-5][0-9]:[0-5][0-9]' OR r GLOB '[0-9][0-9]:[0-5][0-9]:[0-5][0-9]'
              THEN CAST(substr(r, 1, instr(r, ':') - 1) AS INTEGER) * 3600
                   + CAST(substr(r, -5, 2) AS INTEGER) * 60 + CAST(substr(r, -2) AS INTEGER)
            WHEN r GLOB '[0-9]:[0-5][0-9]' OR r GLOB '[0-9][0-9]:[0-5][0-9]'
              THEN CAST(substr(r, 1, instr(r, ':') - 1) AS INTEGER) * 60 + CAST(substr(r, -2) AS INTEGER)
          END AS s
          FROM (SELECT json_extract(detail_json, '$.run_time') AS r)));

-- The same first columns as before, so a title's files are still found by it.
DROP INDEX library_file_title;
CREATE INDEX library_file_title ON library_file(instance_id, kind, title_arr_id, size, quality, run_seconds);
