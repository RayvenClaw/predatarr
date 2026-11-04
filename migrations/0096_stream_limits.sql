-- Stream limits and bandwidth caps as settings (docs/specs/streaming.md §36). The defaults are what
-- was compiled in before: one stream per user, three in all, two minutes idle, and no caps.
ALTER TABLE stream_settings ADD COLUMN stream_per_user INTEGER NOT NULL DEFAULT 1 CHECK (stream_per_user BETWEEN 1 AND 10);
ALTER TABLE stream_settings ADD COLUMN stream_total INTEGER NOT NULL DEFAULT 3 CHECK (stream_total BETWEEN 1 AND 32);
ALTER TABLE stream_settings ADD COLUMN stream_idle_s INTEGER NOT NULL DEFAULT 120 CHECK (stream_idle_s BETWEEN 30 AND 3600);
ALTER TABLE stream_settings ADD COLUMN stream_detach_s INTEGER NOT NULL DEFAULT 30 CHECK (stream_detach_s BETWEEN 5 AND 300);
ALTER TABLE stream_settings ADD COLUMN download_limit_mbps INTEGER NOT NULL DEFAULT 0 CHECK (download_limit_mbps BETWEEN 0 AND 100000);
ALTER TABLE stream_settings ADD COLUMN serve_limit_mbps INTEGER NOT NULL DEFAULT 0 CHECK (serve_limit_mbps BETWEEN 0 AND 100000);
