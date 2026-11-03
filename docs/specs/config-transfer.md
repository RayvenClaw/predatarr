# Configuration transfer

Status: built 2026-11-03 (draft 0.1). Extends the configuration export and restore of
[SPEC.md](../SPEC.md) §7.5 (`/backup/config`); SPEC §1 lists "declarative instance config" as later.

The export was already secret-free, and its restore already previewed (`dry_run`) and applied in
one transaction. It could not rebuild a predatarr, though: a restore never created an instance or
indexer (it has no API key), and providers, channels and several settings were not in the file.

## 1. What the file holds now

Besides targets, instance settings and assignments, indexers and links, title aliases and discovery:

| Section | Holds | Never holds |
|---|---|---|
| `usenet_providers` | name, host, port, user name, connections, pipeline depth, primary/backup, on/off | password, extra CA |
| `notify_channels` | name, kind, events, on/off | address, topic, token, password, recipients, proxy |
| `retention` | the data retention settings | — |
| `snapshot_schedule` | when snapshots are written and how many are kept | — |
| `stream_settings` | `convert_video` | the Usenet proxy (proxies hold secrets) |

The format stays `predatarr-config` version 1: every new section is optional, so older files restore
as before. A predatarr from before this change refuses a new file (unknown fields), with its usual
message.

## 2. Secrets at restore time

A restore request may carry `secrets` (never exported, never stored in the file, never echoed):
`instance_keys`, `indexer_keys` and `usenet_passwords`, each a map from the name in the file to the
key or password. With one, what is missing here is created:

- **Instance:** kind, name and URL from the file; plain http only if the file's URL was http (it was
  allowed there); the restored settings and assignments apply in the same restore; its worker starts
  after them.
- **Indexer:** created without a proxy (proxies are not in the file); its saved settings and links
  apply in the same restore.
- **Usenet provider:** created with the password; no extra CA.

A dry run lists in `secrets_needed` what lacks a secret (`instance`, `indexer`, `usenet_provider`,
with the name); the GUI asks for those, empty fields skip. Everything is validated before anything
is created: the whole plan runs once on a copy first. Creation happens before the transaction that
writes the rest, so a failure in that transaction leaves the created rows; restoring again then
finds them by name.

## 3. What a restore never does

Delete anything; change a URL, key, password or proxy of something that exists; switch index sync
or *arr writes on or off (as before); recreate a notification channel (its address is a secret: it
is reported as `notify_channels_skipped`).

Restoring `retention` with shorter periods deletes older records at the next cleanup; the preview
says so.
