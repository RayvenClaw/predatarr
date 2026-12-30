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
| `download_clients` | name, kind, category, on/off | address, user name, API key or password, proxy |
| `retention` | the data retention settings | — |
| `snapshot_schedule` | when snapshots are written and how many are kept | — |
| `update_check` | whether the daily check for new versions is on | — |
| `stream_settings` | `convert_video`, `grab_check`, `cast_http`, stream limits per user and in all, idle and detach seconds, download and serving caps, saved NZB check days | the Usenet proxy (proxies hold secrets) |
| `usenet_providers` (more) | quota gigabytes and days, retention days | what was used this period |
| `indexers` (more) | what the daily query and grab limits count over (`queries_unit`, `grabs_unit`) and `use_reported_limits`; `multi_languages` | — |
| `clients` | name, on/off, the indexers it may use (by name), categories, minimum seeders, requests per minute, grabs per day | the key itself |
| `title_yield` | the switches on the extra searches of language titles | — |
| `cache` | the indexer cache's maximum age | — |
| per instance `series_ignores`, `original_languages` | ignored series (with end and reason) and original languages set per title | — |

Instance settings (`settings`) and targets already carry the rest: queue modes, `max_queue_gb`, the
no-progress settings, `download_client_gate`, `rearm_on_config_change`, group-block settings, and the
target fields (`undetermined_subtitles`, quality rules, per-target hunt policy). A restore keeps the
queue modes and the formats and delay modes set here, as before.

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
- **Usenet provider:** created with the password; no extra CA. One that exists here keeps its host, port
  and user name along with its password: the file must not decide where a stored password is sent.

A dry run lists in `secrets_needed` what lacks a secret (`instance`, `indexer`, `usenet_provider`,
with the name); the GUI asks for those, empty fields skip. Everything is validated before anything
is created: the whole plan runs once on a copy first. Creation happens before the transaction that
writes the rest, so a failure in that transaction leaves the created rows; restoring again then
finds them by name.

A new section is optional in the file and keeps what is set here when absent (units, quotas, stream
limits), so older files restore as before.

**Client keys.** The export lists each client with its settings and no key. A restore updates the
settings of a client with the same name; one that does not exist here is listed in `secrets_needed`
as `client_key` and must be created again in Settings (a new key is shown once). A client that names
an indexer missing here is left as it is (`clients_skipped`): dropping the name would widen the list.
An export of a client whose indexers were all deleted is switched off.

**Keeping it complete.** `tests/config_export.rs` lists every table and column of the database as
exported (mapped to a field of the file), left out with a reason (state, a secret, derived data), or
not configuration. A migration that adds a column or table without a decision fails that test, so
a new setting cannot be forgotten.

## 3. What a restore never does

Delete anything; change a URL, key, password or proxy of something that exists; switch index sync
or *arr writes on or off (as before); recreate a notification channel (its address is a secret: it
is reported as `notify_channels_skipped`); recreate a download client (its address and key are secrets: it is
reported as `download_clients_skipped`, and one that exists only gets its category and switch back); switch
`allow_release_push` (sending releases to an *arr) on.

Restoring `retention` with shorter periods deletes older records at the next cleanup; the preview
says so.
