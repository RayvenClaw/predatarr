-- An instance paused because the *arr refused the API key (401/403) is tried again on a timer, as
-- indexers are (0077): 1 h after the first refusal in a row, 6 h after the second, 24 h after every
-- later one. `auth_retries` counts the refusals in a row; `auth_retry_at` is when the next try is
-- due (NULL: try at once; an instance paused before this change is tried at its worker's start).
-- A good answer, a new key or Resume clears both. A pause by hand ("user") is never retried.
ALTER TABLE instance ADD COLUMN auth_retries INTEGER NOT NULL DEFAULT 0 CHECK (auth_retries >= 0);
ALTER TABLE instance ADD COLUMN auth_retry_at INTEGER;
