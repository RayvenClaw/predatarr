# Notifications, media servers, download clients and proxies

All of these are under **Settings → Connections**. Their addresses, keys and passwords are stored encrypted and
never shown again. [Usenet providers](streaming.md#set-it-up) are there too.

## Notifications

predatarr sends word to [ntfy](https://ntfy.sh), a webhook or by email. Each channel picks its own events, and none
is on by default. Among them: a proposal waits on Downloads, announced titles wait for approval, an item used up its
attempts, a snapshot failed, the disk is nearly full, an instance or indexer refused its key, a sign-in was locked, a
certificate or a paid account runs out, and, as good news, items now meet their target.

- A message holds fixed text, counts and the instance's own name. It never names a release, title, provider, user
  or address, because it leaves your network.
- The same news within a minute becomes one message with a count, and comes again after ten minutes at the earliest.
- It is https only, unless you allow plain http for a server on your own network. Email is TLS or STARTTLS.
- A webhook with a secret is signed: `X-Predatarr-Signature: sha256=` and the HMAC-SHA256 of the timestamp, a dot
  and the body.

**Test** sends a message at once. The details: [specs/notifications.md](specs/notifications.md).

## Media servers

After a hunt replaced a file, Jellyfin, Emby or Plex often go on showing the old file's audio and subtitles until
their next scan. A server added here is told to look at that title again. Titles are found by their TMDB, TVDB or
IMDb id, never by name. The details: [specs/media-servers.md](specs/media-servers.md).

## Download clients

With a SABnzbd or NZBGet added here, a release from the [manual search](indexers.md#manual-search) or the
[NZB library](streaming.md#the-nzb-library) can be **sent** to it. predatarr's own hunt never does that: there Radarr
and Sonarr choose. An instance can also allow being sent a release directly (**Settings → Download manager → Allow
sending releases to this instance**). It then applies its own profile and says why when it refuses.

A client can also be [linked to an instance](downloads.md#link-the-download-client), so that hunting waits while the
client is paused or full.

## Proxies and VPNs

Save http, https, socks5 and socks5h proxies, and WireGuard and OpenVPN connections. **Test** shows the address your
requests would leave from (it asks `www.cloudflare.com`; nothing else does). Then pick one:

- per indexer, on the Indexers page;
- for all **Usenet traffic**, below the list: streams, video downloads, and the NZB itself when its indexer has no
  proxy;
- per notification channel or download client.

For a VPN, paste its config or choose the file: a WireGuard `.conf`, or an OpenVPN `.ovpn` with its certificates and
keys inside. predatarr runs the VPN itself. The container needs no extra rights, no `/dev/net/tun` and no second
container, and only what you send through it takes the tunnel, name lookups included. OpenVPN needs a tun server with
an AES-GCM or ChaCha20 data cipher.

**A second VPN can stand by.** Save both, then edit the first and pick the other under **Backup VPN**. When the first
does not answer any more, or has no internet behind it, new connections go through the backup, and return once the first has been back for half a
minute. A server that goes silent is noticed after about 25 seconds, for OpenVPN after three of its pings if that is
longer; what was open through it fails and connects again. The list says **In use now** while the backup carries the
traffic. **Test** always tests the one VPN alone.

A VPN that still answers but has no internet is noticed after about 20 seconds. As long as your traffic gets through,
nothing is asked. When a connection fails, predatarr tries to reach `1.1.1.1` (Cloudflare) and `9.9.9.9` (Quad9)
through that VPN. They see the VPN's address, not yours, and are sent no data. A VPN without a backup is never
checked this way.

**A failed proxy stops the traffic.** Without a backup VPN, or with both down, it never goes out directly instead,
and a proxy in use cannot be deleted.
`socks5h` also leaves name lookups to the proxy. Logins are not in the configuration backup, so add proxies again
after rebuilding an install. The details: [SPEC §7.11](SPEC.md).
