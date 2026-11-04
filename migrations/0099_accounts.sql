-- Account management (SPEC §8.1): when a user last signed in, API key expiry and scope, and where
-- and with what each session was opened.
ALTER TABLE "user" ADD COLUMN last_login_at INTEGER;
-- NULL: the key never expires. `read` keys are refused every method but GET and HEAD.
ALTER TABLE api_key ADD COLUMN expires_at INTEGER;
ALTER TABLE api_key ADD COLUMN scope TEXT NOT NULL DEFAULT 'full' CHECK (scope IN ('full', 'read'));
-- The client address (as the proxy rules trust it) and a short device name made from the
-- User-Agent ("Firefox on Linux"); the raw User-Agent is never stored.
ALTER TABLE session ADD COLUMN ip TEXT;
ALTER TABLE session ADD COLUMN device TEXT;
