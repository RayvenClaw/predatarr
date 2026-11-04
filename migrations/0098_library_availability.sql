-- Is a saved NZB still on Usenet? (docs/specs/nzb-library.md "Availability"). The result of the last
-- STAT sample, the age of the oldest post from the NZB's own date, and the retention a provider
-- advertises, for an age hint. The periodic check is off until a setting turns it on.
ALTER TABLE nzb_library ADD COLUMN posted_at INTEGER;
ALTER TABLE nzb_library ADD COLUMN avail_state TEXT CHECK (avail_state IN ('ok', 'partial', 'expired'));
ALTER TABLE nzb_library ADD COLUMN avail_checked_at INTEGER;
ALTER TABLE nzb_library ADD COLUMN avail_sampled INTEGER NOT NULL DEFAULT 0;
ALTER TABLE nzb_library ADD COLUMN avail_missing INTEGER NOT NULL DEFAULT 0;
ALTER TABLE usenet_provider ADD COLUMN retention_days INTEGER NOT NULL DEFAULT 0 CHECK (retention_days BETWEEN 0 AND 20000);
ALTER TABLE stream_settings ADD COLUMN library_check_days INTEGER NOT NULL DEFAULT 0 CHECK (library_check_days BETWEEN 0 AND 365);
