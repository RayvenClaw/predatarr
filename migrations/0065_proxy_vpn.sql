-- WireGuard and OpenVPN as saved proxies (SPEC §7.11). `url_enc` then holds the sealed config, and
-- `host` and `port` the server it names, for the list. The column is replaced rather than the table
-- rebuilt: indexers and Usenet hold RESTRICT references to this table, which a rebuild would trip.
ALTER TABLE proxy_server RENAME COLUMN scheme TO old_scheme;
ALTER TABLE proxy_server ADD COLUMN scheme TEXT NOT NULL DEFAULT 'socks5h'
    CHECK (scheme IN ('http', 'https', 'socks5', 'socks5h', 'wireguard', 'openvpn'));
UPDATE proxy_server SET scheme = old_scheme;
ALTER TABLE proxy_server DROP COLUMN old_scheme;
