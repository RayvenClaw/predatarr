-- A data quota per Usenet provider (docs/specs/streaming.md §37): gigabytes per period of `quota_days`
-- days, 0 = none. The counter is written by the hub, so a restart keeps it.
ALTER TABLE usenet_provider ADD COLUMN quota_gb INTEGER NOT NULL DEFAULT 0 CHECK (quota_gb BETWEEN 0 AND 1000000);
ALTER TABLE usenet_provider ADD COLUMN quota_days INTEGER NOT NULL DEFAULT 30 CHECK (quota_days BETWEEN 1 AND 366);
ALTER TABLE usenet_provider ADD COLUMN quota_used_bytes INTEGER NOT NULL DEFAULT 0 CHECK (quota_used_bytes >= 0);
ALTER TABLE usenet_provider ADD COLUMN quota_started INTEGER NOT NULL DEFAULT 0;
