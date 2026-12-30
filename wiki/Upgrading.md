## Hear of new versions

Switch on **Settings → System → Updates → Check for new versions**. predatarr then asks GitHub once a day, and shows an arrow beside its name when a newer version is out. It is off by default, and predatarr never updates itself.

After an update, **What's new** opens once with what changed.

## Upgrade

1. Read the [changelog](https://github.com/RayvenClaw/predatarr/blob/main/CHANGELOG.md) for the versions in between.
2. Put the new version into `.env`:

   ```sh
   PREDATARR_IMAGE=ghcr.io/rayvenclaw/predatarr:v7.1.0
   ```

3. Pull and start it:

   ```sh
   docker compose pull
   docker compose up -d
   ```

4. Look at **Settings → System → Status**: the version should be the new one, and the Dashboard should show no problems.

| Tag | Follows |
|---|---|
| `:v7.1.0` | exactly this version |
| `:latest` | the newest release |

## What happens to the database

If the new version needs to change the database, it first writes a copy to `/data/migration-snapshots/`. The newest two are kept. If the copy cannot be written, for example because the disk is full, predatarr does not start. Free some space and start it again.

## Go back

An older version cannot open a database that a newer one has changed. Go back with the copy:

1. `docker compose stop predatarr`
2. Put the old version into `.env`.
3. Restore the copy, with the old image:

   ```sh
   docker compose run --rm predatarr restore /data/migration-snapshots/premigrate-20261104-101500Z-v82.db
   ```

   Use the name of your own copy. The log names it (`wrote a snapshot before migrating`), and it lies in the `migration-snapshots` folder of the data volume.

4. `docker compose up -d`

What predatarr did since the copy was made is gone. Radarr and Sonarr keep their own state. `restore` refuses a second run while a `predatarr.db.before-restore` file is there. Move it away first.
