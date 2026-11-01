-- Foreign keys of 0060 and 0061 without an index: deleting a user or a proxy would scan these.
CREATE INDEX login_challenge_user ON login_challenge(user_id);
CREATE INDEX stream_settings_proxy ON stream_settings(proxy_id);
