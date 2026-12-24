# Quickstart

You need Docker with Compose, and a Sonarr (4 or newer) or Radarr (5 or newer) that predatarr can
reach over the network.

## 1. Get the image

Use the published image (see [Upgrading](upgrading.md) for the tags), or build your own from a
checkout:

```sh
docker build -t predatarr:local .
```

## 2. Create the settings

predatarr needs one secret: the key that encrypts the API keys and passwords it stores. Create it
once and keep a copy somewhere else. A lost key means typing every stored key and password again.

```sh
cat > .env <<EOF
PREDATARR_IMAGE=predatarr:local
PREDATARR_SECRET_KEY=$(docker run --rm --network none predatarr:local gen-key)
PREDATARR_ADMIN_PASSWORD=choose-12-to-256-characters
PREDATARR_HOST_IP=192.168.1.20
EOF
```

`.env` holds secrets and stays out of git (this repository's `.gitignore` already lists it). The
admin password is only read while no user exists. `PREDATARR_HOST_IP` is the address of the machine:
the port is published there and the generated certificate is valid for it. Leave it out to keep the
port on `127.0.0.1`.

## 3. Start it

```sh
docker compose -f compose.deploy.yaml up -d
```

Open `https://192.168.1.20:9797/` and sign in as `admin`. predatarr makes its own certificate
authority and a certificate on first start, so the browser warns once. Installing the authority ends
the warning and lets a phone install predatarr as an app ([how](https.md)).

The container runs as a non-root user with a read-only root file system and no capabilities. The volume
`/data` holds the database, the generated certificates and the snapshots. A second one, `/offline`, is for
videos you choose to keep on the server, and stays empty until you do.

## 4. Connect an *arr

Instances, Add instance: give the address of Radarr or Sonarr and its API key (the *arr's Settings,
General). predatarr syncs the library and evaluates it against the [targets](targets.md) you make under
Upgrades, Targets. Nothing is searched until an instance has a target and its hunt is on. The *Get
started* card on the Dashboard walks through it.

Look at the instance's Preflight tab before you let it hunt: it says what in Radarr's or Sonarr's own
settings would keep a better file out ([more](radarr-sonarr.md)).

## 5. Make it safe to leave running

- Scheduled snapshots are on by default (Settings, Data and backups): daily, the last seven kept.
- Settings, Connections, Notifications can tell you when a snapshot fails, the disk is nearly full
  or the database check finds damage.
- Read [Backups](backups.md) once, before you need it.

What else predatarr can do, with pictures, is in the [README](../README.md#what-it-can-do); every topic has
[a page of its own](README.md).

## Without Compose

```sh
docker run -d --name predatarr --restart unless-stopped \
  --read-only --cap-drop ALL --security-opt no-new-privileges \
  -p 127.0.0.1:9797:9797 -v predatarr-data:/data \
  -e PREDATARR_SECRET_KEY -e PREDATARR_ADMIN_PASSWORD \
  predatarr:local
```

Create another user later with `docker exec -i predatarr /predatarr user add NAME` (the password is
read from standard input).
