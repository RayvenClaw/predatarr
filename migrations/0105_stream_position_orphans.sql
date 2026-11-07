-- Playback positions are kept under `user:<name>` and `api_key:<id>`. Before 0105 a rename or a
-- delete left them behind, and a later account of the same name (or a key given the same id)
-- found them. Renames and deletes now move or drop them; this drops what was already left. The
-- names compare exactly, as the lookups do, so rows left by a change of case go too.
DELETE FROM stream_position
WHERE (actor LIKE 'user:%' AND actor NOT IN (SELECT 'user:' || username FROM "user"))
   OR (actor LIKE 'api_key:%' AND actor NOT IN (SELECT 'api_key:' || id FROM api_key));
