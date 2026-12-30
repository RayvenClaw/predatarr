# Upgrading and rolling back

## Images and versions

Releases are tagged `vMAJOR.MINOR.PATCH`. The image of each is published to GitHub's container registry (or
where the repository's [settings](development.md#releases) send it) as `:vX.Y.Z`, `:latest` and `:sha-<commit>`. Set
the image you want in `.env`:

```sh
PREDATARR_IMAGE=ghcr.io/OWNER/predatarr:v4.9.0
```

(`OWNER` is the GitHub account the repository belongs to, in lower case. The default in
`compose.deploy.yaml` is `predatarr:local`, which you build yourself.) Pin a version tag rather than
`:latest`, so an upgrade is something you decide. The running version is shown in Settings, System,
Status, and `predatarr --version` prints it.

## Hear of new versions

Switch on **Check for new versions** in Settings, System, Updates. predatarr then asks GitHub once a day which versions are
out, and an arrow appears beside its name when there is a newer one. It is off by default. GitHub sees your server's
internet address and the version that asks, nothing else, and predatarr never updates itself. *Check now* asks once.

After an update, **What's new** opens once for each administrator with what changed since the version before. It needs no
internet, and Settings, System, Updates shows it again.

## Upgrade

```sh
docker compose -f compose.deploy.yaml pull        # or: docker build -t predatarr:local .
docker compose -f compose.deploy.yaml up -d
```

Look at Settings, System, Status afterwards: the version, the schema version, and the Problems card on
the Dashboard should be empty.

## What the upgrade does to the database

predatarr migrates its database when it starts. Before it changes anything on an existing database it
writes a consistent copy next to it:

```
/data/migration-snapshots/premigrate-20261104-101500Z-v82.db
```

The number after `v` is the schema version the database had. The newest two copies are kept
(`PREDATARR_MIGRATION_SNAPSHOTS`, 0 to 20; `0` turns it off). A start with nothing to migrate, and a
new database, write no copy. If the copy cannot be written (for example the disk is full), predatarr
does not start: a migration without a way back is worse than a delayed start. Free space, or set
`PREDATARR_MIGRATION_SNAPSHOTS=0` knowingly.

The copy holds the same data as the database, including sessions and encrypted secrets, and lives in
the same private directory. It needs as much disk space as the database.

## Roll back

An upgrade that migrated the database cannot be undone by starting the old image: the old program
refuses a database newer than it understands. Go back with the copy:

1. Stop predatarr: `docker compose -f compose.deploy.yaml stop predatarr`
2. Put the old image in `.env`.
3. Restore the copy, using the old image (so it checks the schema against the program that will run):

   ```sh
   docker compose -f compose.deploy.yaml run --rm predatarr \
     restore /data/migration-snapshots/premigrate-20261104-101500Z-v82.db
   ```

4. Start it: `docker compose -f compose.deploy.yaml up -d`

`restore` checks the file before it touches anything: it must be a SQLite database that passes
`quick_check`, whose migrations this build knows with the same contents, and none of them newer than
this build. It copies the file next to the database, moves the replaced database to
`predatarr.db.before-restore` (and a pending write-ahead log to `predatarr.db.before-restore-wal`) and
puts the copy in place. It refuses while predatarr is running, and it refuses a second restore while a
`.before-restore` file exists: move or delete it first, so a second mistake cannot destroy the
original. Everything done since the copy was taken (hunts, grabs, settings) is gone with it; the *arr
keeps its own state.

The same command restores a scheduled snapshot from `/data/backups/`. Those have sessions, API keys
and the indexer cache removed, so you sign in again and make new API keys.

The data volume itself is the other backup. With predatarr stopped:

```sh
docker run --rm --volumes-from "$(docker compose -f compose.deploy.yaml ps -aq predatarr)" \
  -v "$PWD":/out alpine tar czf /out/predatarr-data.tgz -C /data .
```

It takes the volume from the container, because Compose puts the project's name in front of the volume's.
The archive also holds the private keys of the generated certificates, so keep it to yourself.
