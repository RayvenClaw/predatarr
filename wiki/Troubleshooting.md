**Look at two places first:** the *Needs attention* card on the Dashboard, and **Settings → System → Status**. For a movie or episode that is not getting fixed, see [Why is it not fixed?](https://github.com/RayvenClaw/predatarr/wiki/Why-is-it-not-fixed)

## It does not start

`docker compose logs predatarr` says why.

| The log says | What to do |
|---|---|
| A variable's name and a rule | That setting is missing or wrong, see [Configuration](https://github.com/RayvenClaw/predatarr/wiki/Configuration) |
| `another predatarr is already using this data directory` | Stop the other container that uses the same `/data` |
| `the snapshot before migrating failed` | The disk is full or not writable. Free some space. |
| `VersionMissing`, or a migration error | The database is newer than this version. Use the newer image, or [go back properly](https://github.com/RayvenClaw/predatarr/wiki/Upgrading#go-back). |
| `/data` cannot be written | Give the folder to the container's user: `65532:65532`, on Unraid `99:100` |

## I cannot open it or sign in

| What you see | What to do |
|---|---|
| Nothing answers | Use `https://`, not `http://`. Without `PREDATARR_HOST_IP` it is reachable only from the machine itself. |
| "The connection is not private" | Expected with its own certificate. [Trust it once.](https://github.com/RayvenClaw/predatarr/wiki/HTTPS-and-the-phone-app) |
| 403 `origin_rejected`, or nothing saves | Set `PREDATARR_PUBLIC_ORIGIN` to the address in the browser's bar |
| Everyone is locked out | Five wrong passwords lock for 15 minutes. Behind a proxy, set `PREDATARR_TRUSTED_PROXIES`. |
| Lost password, codes or device | [Locked out](https://github.com/RayvenClaw/predatarr/wiki/Users-and-sign-in#locked-out) |
| No passkey button | Passkeys need [a name and a trusted certificate](https://github.com/RayvenClaw/predatarr/wiki/Users-and-sign-in#passkeys) |

## Radarr, Sonarr and indexers

| What you see | What to do |
|---|---|
| predatarr cannot reach Radarr | Do not use `localhost`. Use the machine's address or the container's name. Tick *Allow plain HTTP* for `http://`. |
| An instance is paused, `auth_failed` | Its API key was refused. Enter the right one under Instances. |
| Radarr cannot use predatarr as an indexer | Use its `http://` address in Index sync, see [Indexers](https://github.com/RayvenClaw/predatarr/wiki/Indexers#if-radarr-cannot-connect) |
| Releases are missing | Open the search in **Indexers → Request log**. It names the rule that removed each. |
| Many items say *Can't tell* | Switch on *Analyse video files* in Radarr and Sonarr |

## Storage

| What you see | What to do |
|---|---|
| The disk is nearly full | Shorten **Settings → Data and backups → Data retention**, and delete old files in `/data/backups` and `/data/migration-snapshots` |
| The database check found damage | Stop predatarr and [restore](https://github.com/RayvenClaw/predatarr/wiki/Backups#restore-a-snapshot) the newest snapshot from before it |

## Logs

**Setup → Logs** shows the log live and can download it. For more detail, raise the level under **Settings → System**. It returns to normal at the next restart.

## Ask for help

Open an [issue](https://github.com/RayvenClaw/predatarr/issues) with the version (Settings → System → Status), what you did, what happened, and the downloaded log. Keys and passwords are removed from it, and it names nothing you searched for or streamed. Read it before you share it anyway.

Please report security problems [privately](https://github.com/RayvenClaw/predatarr/blob/main/SECURITY.md) instead.
