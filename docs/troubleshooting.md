# Troubleshooting

## Start with one place

Settings, System, Status shows the version, how long predatarr has run, the database size and schema,
free space on the data volume, the last database check, and every background job with its last result
and next run (with a Run now button for the ones that are safe to start by hand). The Dashboard shows
a Needs attention card when something is wrong: a paused instance, a failing or disabled indexer, a
paused Usenet provider, low disk space, a failed snapshot or database check.

## Is it up

- `GET /api/v1/health` answers `{"status":"ok"}` while the process runs. It touches nothing.
- `GET /api/v1/ready` answers 200 only when the database answers and every migration is applied.
  Use it where "started" is not enough.
- `docker compose -f compose.deploy.yaml ps` shows the container's health: the image checks `/api/v1/health` itself.

## Logs

Settings and the Logs page show the last 10 000 lines since the start. The Logs page has a Download
link for what it shows (credentials replaced by `[redacted]`) and one for the warnings and errors that
are kept in the database across restarts (14 days by default; Settings, Data and backups, Data retention). From a
terminal, `docker compose -f compose.deploy.yaml logs predatarr` shows what goes to standard error, one JSON object per line
(`PREDATARR_LOG_FORMAT=pretty` for people).

To see more, raise the level in Settings, System without a restart, or set `PREDATARR_LOG=debug`. A
change in Settings lasts until the next restart, so it cannot stay on by accident. When you report a
problem, the downloaded log is safe to attach: nothing in it names a release or a folder you searched
for or streamed, and keys and passwords are removed. Read it before you share it anyway.

## Common failures

| What you see | Why, and what to do |
|---|---|
| The container exits at once, the log names a variable | A setting is missing or wrong. `PREDATARR_SECRET_KEY` is required; the message names the rule that failed. |
| `another predatarr is already using this data directory` | A second server on the same `/data`. Stop the other one. After a crash the lock is released by the system; nothing to delete. |
| `the snapshot before migrating failed` | The upgrade copy could not be written (disk full or not writable). Free space, or start knowingly with `PREDATARR_MIGRATION_SNAPSHOTS=0`. |
| `encountered unexpected or invalid data: ... VersionMissing` or a migration error | The database is newer than this image: you started an older version after an upgrade. Use the newer image, or [restore the copy](upgrading.md#roll-back). |
| The browser says the connection is not private | The generated certificate is not trusted yet. Install the local CA (Settings, System, Install as an app), or give your own certificate. |
| Sign-in answers 403 `origin_rejected` or the page loads but nothing saves | Behind a proxy: set `PREDATARR_PUBLIC_ORIGIN` to the address in the browser's bar. The log line names what was compared. |
| Everyone is locked out after a few wrong passwords | Five failures per user and address lock for 15 minutes. Behind a proxy, set `PREDATARR_TRUSTED_PROXIES` so users are told apart. |
| Lost the two-factor codes | `docker compose -f compose.deploy.yaml exec predatarr /predatarr user reset-2fa NAME` |
| "Passkeys need predatarr opened under a name", or no passkey button on the sign-in page | Browsers allow passkeys only for a site name, never an IP address, and only with a certificate they trust. Open predatarr as `https://predatarr.lan:9797` (add the name with `PREDATARR_TLS_HOSTS`, or set `PREDATARR_PUBLIC_ORIGIN`) and trust its certificate (Settings → Install as an app). A passkey works only under the name it was added at. |
| A device with a passkey was lost | Sign in with the password and remove the passkey under Settings → Account, or run `docker compose -f compose.deploy.yaml exec predatarr /predatarr user remove-passkeys NAME`. |
| No password at all | `docker compose -f compose.deploy.yaml exec predatarr /predatarr user passwd NAME` asks for a new one. |
| An instance is paused with `auth_failed` | The *arr refused the API key. Fix the key under Instances (that resumes it). predatarr also tries the stored key again by itself after 1 h, 6 h, then daily, and resumes when it is accepted. |
| An *arr cannot use the indexer proxy | It must reach predatarr's address and trust its certificate (or use plain http on a private network). See the indexer proxy page under Indexers. |
| A Usenet provider is paused | Repeated failures opened its breaker. The Streams page shows the reason (a wrong password, a connection limit); it retries by itself. |
| The disk is nearly full | Settings, Data and backups, Data retention shortens how long logs and statistics are kept; delete old files in `/data/backups` and `/data/migration-snapshots`. |
| The database check found damage | Stop predatarr and [restore](backups.md#restore) the newest snapshot from before it. |

## Asking for help

Include the version (Status), what you did, and the downloaded log. For a security problem, follow
[SECURITY.md](../SECURITY.md) instead of opening a public issue.
