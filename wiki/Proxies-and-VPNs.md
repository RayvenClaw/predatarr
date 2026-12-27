**Settings → Connections → Proxies** saves http, https, socks5 and socks5h proxies, and WireGuard and OpenVPN connections. **Test** shows the address your requests would leave from.

## Add a VPN

Paste its config or choose the file: a WireGuard `.conf`, or an OpenVPN `.ovpn` with its certificates and keys inside.

predatarr runs the VPN itself. The container needs no extra rights, no `/dev/net/tun` and no second container. OpenVPN needs a tun server with an AES-GCM or ChaCha20 data cipher.

## Choose what goes through it

| Traffic | Where to choose it |
|---|---|
| One indexer | On the Indexers page |
| All Usenet traffic of predatarr: streams and video downloads | Below the list of proxies |
| A notification channel or download client | In its own settings |

Everything else goes out directly. Your download client's own traffic is not affected.

> [!IMPORTANT]
> **A failed proxy or VPN stops its traffic.** It never goes out directly instead.

## A backup VPN

Save both, edit the first and pick the other under **Backup VPN**. New connections go through the backup when the first does not answer, or answers but has no internet. They return once the first has been back for half a minute. The list says **In use now** while the backup carries the traffic.

| What happens | Noticed after about |
|---|---|
| The server goes silent | 25 seconds |
| It answers but has no internet | 20 seconds |

To tell whether a VPN has internet, predatarr tries to reach `1.1.1.1` and `9.9.9.9` through it, but only after a connection failed and only when a backup is involved. They see the VPN's address, not yours.

## Good to know

- `socks5h` also leaves name lookups to the proxy. So does a VPN.
- Proxy logins are not in the configuration export. Add proxies again after rebuilding an install.
