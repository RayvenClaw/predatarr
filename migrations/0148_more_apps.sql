-- Lidarr, Readarr, Chaptarr and Whisparr beside Radarr and Sonarr (docs/specs/more-apps.md §8).
-- Only the list of kinds that `instance` takes grows. A CHECK can be changed by building the table
-- anew, which would empty every table that refers to it (ON DELETE CASCADE, and the foreign keys
-- cannot be switched off within a migration's transaction). So the text of the table's definition
-- is changed instead, as SQLite describes for a CHECK that no stored row can break:
-- https://www.sqlite.org/lang_altertable.html#otheralter
PRAGMA writable_schema = ON;
UPDATE sqlite_schema
SET sql = replace(
    sql,
    'CHECK (kind IN (''radarr'', ''sonarr''))',
    'CHECK (kind IN (''radarr'', ''sonarr'', ''lidarr'', ''readarr'', ''chaptarr'', ''whisparr'', ''whisparr_v3''))'
)
WHERE type = 'table' AND name = 'instance';
-- Creating a table raises the schema's version, so every connection reads the definitions again.
CREATE TABLE more_apps_marker (id INTEGER PRIMARY KEY);
DROP TABLE more_apps_marker;
PRAGMA writable_schema = RESET;
