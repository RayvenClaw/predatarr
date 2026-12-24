# Backups

predatarr has four kinds of copy. They answer different questions.

| Copy | Holds | Made | Use it to |
|---|---|---|---|
| Scheduled snapshots | the database without sessions, API keys and the indexer cache | on a schedule, into `/data/backups/` | recover from a damaged or lost database |
| Database download | the same, as one file | on request, Settings, Data and backups, Backup | keep a copy off the machine |
| Copies before an upgrade | the whole database | before a migration, into `/data/migration-snapshots/` | [roll back an upgrade](upgrading.md#roll-back) |
| Configuration export | targets, instance settings, indexers, providers, notification channels, schedules, without any secret | on request, Settings, Data and backups, Backup | rebuild a predatarr on another machine, or review settings as text |

## Scheduled snapshots

Settings, Data and backups, Scheduled snapshots. On by default: every night at 03:17 UTC, the newest seven kept.
Set the time (a cron expression in a fixed UTC offset), the count and an age limit. A snapshot is
written under a hidden name, synced and then renamed, so a file with a snapshot's name is complete.
The newest one is never rotated away. A failed snapshot is shown on the Dashboard and in Settings,
System, and can be sent as a notification.

The newest snapshot, and the newest copy made before an upgrade, hold the whole database. Older ones
leave out the NZBs that manual searches kept (*Search all NZBs*) and the recorded starts of library
entries: predatarr can fetch both again, and together they can be most of the file. Your NZB library,
history and settings are in every copy.

Snapshots live in the same volume as the database. They protect against a damaged database, not a
lost disk: copy them elsewhere (Download in Settings, or back up the volume).

## Restore

With predatarr stopped:

```sh
docker compose -f compose.deploy.yaml run --rm predatarr restore /data/backups/predatarr-20261104-031700Z.db
```

See [Upgrading](upgrading.md#roll-back) for what the command checks and keeps. A file you downloaded
goes into the volume first (copy it to `/data/backups/` or mount it) and is restored by path.

Settings, Data and backups, Backup can also restore a configuration file into a running predatarr, with a preview
first. Secrets are not in that file: type the API keys and passwords again when it asks.

## The database check

Settings, System, Status runs `PRAGMA quick_check` on the database weekly and on request, and shows the
result. A failed check raises a notification if you chose one. Stop predatarr and restore the newest
snapshot that predates the damage.

## Changing the secret key

`PREDATARR_SECRET_KEY` encrypts the API keys and passwords in the database. To replace it (a leaked
key, or you lost track of where it is):

1. Make a new key: `docker run --rm --network none IMAGE gen-key`.
2. Put the new key in `PREDATARR_SECRET_KEY` and the old one in `PREDATARR_SECRET_KEY_PREVIOUS`.
3. Start predatarr. It opens values sealed under either key and seals new ones under the new key.
   This is enough to carry on with, and a good moment to check everything works.
4. Stop predatarr and run `docker compose -f compose.deploy.yaml run --rm predatarr rekey`. It writes a
   copy of the database first (in `/data/migration-snapshots/`; delete it afterwards, because it holds
   the secrets under the old key), then opens every sealed value with the old key and seals it under
   the new one, in one transaction: all of it moves or none of it does. A value that neither key opens
   stops it with nothing changed.
5. Remove `PREDATARR_SECRET_KEY_PREVIOUS` and start predatarr again.

Some things cannot move and are deleted by `rekey`, and it prints how many: the indexer answer cache
(it refills), two-factor recovery codes (the authenticator keeps working; make new codes in Settings,
Two-factor sign-in) and resume positions of the watch page (they are keyed by the old key). Library entries kept on the
server are deleted at the next start, and can be downloaded again. Links that
predatarr handed to your *arr for downloads stop working once the old key is gone; the *arr asks
again.

Scheduled snapshots made before the change hold secrets sealed under the old key. A restore from one
needs the old key as `PREDATARR_SECRET_KEY` (or as `_PREVIOUS`, with `rekey` again).
