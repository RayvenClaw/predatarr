-- Download clients a saved NZB or a search result can be sent to (docs/specs/nzb-library.md,
-- "Sending a release on"): SABnzbd and NZBGet through their HTTP APIs. The API key (SABnzbd) or
-- password (NZBGet) is sealed in `secret_enc` (AAD `download_client:<id>`) and never returned. A
-- client's proxy cannot be deleted from under it: no silent direct route.
CREATE TABLE download_client (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE CHECK (length(name) BETWEEN 1 AND 64),
    kind TEXT NOT NULL CHECK (kind IN ('sabnzbd', 'nzbget')),
    base_url TEXT NOT NULL CHECK (length(base_url) <= 512),
    allow_http INTEGER NOT NULL DEFAULT 0 CHECK (allow_http IN (0, 1)),
    username TEXT CHECK (username IS NULL OR length(username) <= 128),
    secret_enc BLOB NOT NULL,
    category TEXT CHECK (category IS NULL OR length(category) <= 64),
    proxy_id INTEGER REFERENCES proxy_server (id) ON DELETE RESTRICT,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    last_sent_at INTEGER,
    last_error TEXT,
    last_error_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX download_client_proxy ON download_client (proxy_id);
