-- The VPN that takes over while this one does not answer (SPEC §7.11). Both are VPNs, which the API
-- checks. RESTRICT as for everything else that names a proxy: a backup cannot be deleted under it.
ALTER TABLE proxy_server ADD COLUMN backup_id INTEGER REFERENCES proxy_server(id) ON DELETE RESTRICT
    CHECK (backup_id <> id);
CREATE INDEX proxy_server_backup ON proxy_server (backup_id);
