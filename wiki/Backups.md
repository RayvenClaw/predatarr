> [!IMPORTANT]
> A backup is only complete with the secret key. `PREDATARR_SECRET_KEY` (your `.env`) is in none of predatarr's copies. Keep it, and keep it apart from them.

| Copy | Made | Use it to |
|---|---|---|
| Scheduled snapshots | Every night, into `/data/backups/`, seven kept | Recover a damaged database |
| Database download | On request | Keep a copy off the machine |
| Copies before an upgrade | Before the database changes, into `/data/migration-snapshots/` | [Go back a version](https://github.com/RayvenClaw/predatarr/wiki/Upgrading#go-back) |
| Configuration export | On request, as text and without secrets | Rebuild on another machine, or review the settings |

The first, second and last are under **Settings → Data and backups**.

Snapshots are on by default, at 03:17 UTC. You can set the time and your time zone. They lie on the same volume as the database, so they do not protect against a lost disk. Copy them elsewhere, or mount another disk at `/data/backups`.

## Restore a snapshot

```sh
docker compose stop predatarr
docker compose run --rm predatarr restore /data/backups/predatarr-20261104-031700Z.db
docker compose up -d
```

Use the name of your own snapshot. The replaced database is kept as `predatarr.db.before-restore`. Snapshots hold no sessions and no API keys, so sign in again and make new keys.

## Move to another machine

**With the database**, which keeps everything: use the same `PREDATARR_SECRET_KEY` on the new machine, put the downloaded file into its volume, and restore it as above.

**With the configuration export**, for a fresh start without history: load the file under **Settings → Data and backups → Backup**. It shows what would change and asks for the API key of each instance and indexer and the password of each Usenet provider. Proxies and notification channels have to be added again.

## Changing the secret key

1. Make a new one: `openssl rand -hex 32`.
2. In `.env`, put it into `PREDATARR_SECRET_KEY` and the old one into `PREDATARR_SECRET_KEY_PREVIOUS`.
3. `docker compose up -d`, and check that everything works.
4. `docker compose stop predatarr`, then `docker compose run --rm predatarr rekey`.
5. Remove `PREDATARR_SECRET_KEY_PREVIOUS` and start predatarr again.

This deletes your two-factor recovery codes, saved places in videos and videos kept on the server. What else it touches is in the [documentation](https://github.com/RayvenClaw/predatarr/blob/main/docs/backups.md#changing-the-secret-key).
