# Media servers

Status: built (2026-12-01), unverified against a real Emby and Plex (Jellyfin is checked, see §7). Companion to [SPEC.md](../SPEC.md) §5.4 (tracking an import).

After an import replaces a file, a media server often keeps showing the old file's streams (audio
tracks, subtitles) until its next scan. predatarr tells the media server to look at that title
again.

Radarr and Sonarr's own Connect entries (Jellyfin, Emby, Plex) do this for *their* imports. This is
for what predatarr hunted: it works without those entries and does not depend on how they are set up.

## 1. What is told, and when

When the hunt cycle sees an import that belongs to one of its hunts (SPEC §5.4 step 4), it hands the
item's title to the media-server worker. That includes an import that did not fix the item (its file
changed all the same) and one that cannot be judged yet. It does **not** include an import someone
else made.

The worker gathers for 5 seconds (an import wave is one round), drops repeats, takes at most 100
titles, and asks every **enabled** server. The hunt cycle never waits for it. A full queue (512) drops
titles; the server's own scan finds them.

## 2. How a title is found

By its **TMDB, TVDB and IMDb ids** (`item.tmdb_id`, `tvdb_id`, `imdb_id`, already stored since
migration 0090), never by name: no name leaves the host, and the answer is exact. An item without any
id is skipped. An episode counts as its **series**.

| Server | Lookup | Refresh |
|---|---|---|
| Jellyfin, Emby | The library's ids are read **once per round**, 1000 at a time (`GET /Items?Recursive=true&IncludeItemTypes=Movie` or `Series`, `Fields=ProviderIds`, no images, at most 100 pages), and the titles are matched here, by a `ProviderIds` entry equal to one of the title's ids. **Why not the server's filter:** `AnyProviderIdEquals` exists in both APIs, but a real Jellyfin 10.10.7 ignores it (checked with two movies: every value, also one no title has, returned both), so a lookup by it finds whatever the server lists first, not the title | `POST /Items/{id}/Refresh?Recursive=true&MetadataRefreshMode=Default&ImageRefreshMode=None&ReplaceAllMetadata=false&ReplaceAllImages=false`: scans the title's folder and reads changed files again; metadata and images are not replaced |
| Plex | none: Plex has no cheap lookup by external id | `GET /library/sections`, then `GET /library/sections/{key}/refresh` for each library of the kind (`movie` for Radarr titles, `show` for Sonarr titles). Plex's scan reads what changed on disk. A `key` that is not digits is never put into a path |

Key header: `X-Emby-Token` (Jellyfin, Emby), `X-Plex-Token` (Plex); never in the URL, so no proxy log
or error holds it.

## 3. Settings

Settings → Connections → **Media servers**, at most 10. Per server: name (unique, ignoring case),
kind, address, key or token, `allow_http`, on/off.

- The address and key are sealed together (`media_server.config_enc`, AAD `media_server:<id>`), write
  only: no response holds them. The list shows the host.
- https, or http only with `allow_http` (for a server on your own network); no login in the address,
  no `?query` or `#fragment`; link-local, unspecified and multicast addresses are refused, as for
  notifications. The shared client does not follow redirects and refuses those addresses after name
  resolution too.
- Editing without address and key keeps the stored ones, if they still pass under the new
  `allow_http`. The kind cannot change.
- **Test** asks something that needs the key (Jellyfin/Emby `GET /System/Info`, Plex `GET
  /library/sections`), also for a server that is off.
- Part of a secret-key rotation (`predatarr rekey`). Not part of the configuration export: it
  holds a secret (`tests/config_export.rs` lists it).

## 4. What is kept and logged

Per server: titles refreshed, titles not found, the last success and the last failure **code**
(`timeout`, `unreachable`, `auth_failed`, `redirected`, `rejected`, `busy`, `server_error`,
`protocol`, `unreadable`). Never a server's own text (it can echo a key), a title, a path or an
address. A debug log line holds counts and the code. Answers are limited to 8 MiB.

## 5. Not done

- **"This title is now OK" from the server.** Asking the media server what streams it now sees, and
  closing the finding on that, would make a second source of truth for the fix. predatarr already judges
  from the *arr's own mediaInfo (§3.1); the media server's view is the thing being refreshed here, not a
  judge.
- **Path based refresh** (`Library/Media/Updated`, Plex `?path=`). It needs the path as the media
  server sees it, so a path mapping per server, and predatarr stores only paths relative to the
  *arr's root.
- **Per-instance servers.** A server that does not know a title answers "not found" (counted), which
  costs one request.

## 6. Tests

`tests/media_servers.rs`: settings never come back, sealed at rest, audited, capped and validated; the
test button; Jellyfin/Emby refresh only the item whose provider id matches (also against a server that
ignores the filter), lookup by series and by every id; Plex scans the libraries of the kind and only
those; failure codes; titles from item ids once each. `tests/hunt.rs`: an import tells the server.

## 7. Verified and not

Verified against mocks, and against a disposable real **Jellyfin 10.10.7** (`tests/media_servers_live.rs`, ignored: `MEDIA_LIVE_URL`, `MEDIA_LIVE_KEY`, `MEDIA_LIVE_TMDB`; two movies in a library; the key is accepted, the movie with the given TMDB id is found and refreshed (204), another id is "not found", a wrong key is `auth_failed`). That check is what showed `AnyProviderIdEquals` is ignored (§2). **Not
verified:** a real Emby, a real Plex (the scan call and section types follow Plex's documented API),
and whether a given Jellyfin version re-reads streams on a `Default` refresh for a file replaced
under a different name.
