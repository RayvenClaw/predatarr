predatarr runs as one Docker container. On Unraid, use the [template](https://github.com/RayvenClaw/predatarr/wiki/Unraid) instead of this page.

## What you need

- Docker with Compose, on a 64-bit Intel or AMD machine. The published image is built for `linux/amd64` only.
- Radarr 5 or newer, or Sonarr 4 or newer, that predatarr can reach over the network.

## 1. Make a folder with two files

`compose.yaml`:

```yaml
services:
  predatarr:
    image: ${PREDATARR_IMAGE:?set PREDATARR_IMAGE}
    container_name: predatarr
    restart: unless-stopped
    read_only: true
    cap_drop: [ALL]
    security_opt: ["no-new-privileges:true"]
    ports:
      - "${PREDATARR_HOST_IP:-127.0.0.1}:9797:9797"
    env_file:
      - path: .env
        required: false
    environment:
      PREDATARR_SECRET_KEY: ${PREDATARR_SECRET_KEY:?set PREDATARR_SECRET_KEY}
      PREDATARR_ADMIN_PASSWORD: ${PREDATARR_ADMIN_PASSWORD:?set PREDATARR_ADMIN_PASSWORD}
      PREDATARR_TLS_HOSTS: ${PREDATARR_HOST_IP:-}${PREDATARR_TLS_HOSTS:+,${PREDATARR_TLS_HOSTS}}
      PREDATARR_OFFLINE_DIR: /offline
    volumes:
      - predatarr-data:/data
      - ${PREDATARR_OFFLINE_PATH:-predatarr-offline}:/offline

volumes:
  predatarr-data:
  predatarr-offline:
```

`.env`:

```sh
PREDATARR_IMAGE=ghcr.io/rayvenclaw/predatarr:v6.5.0
PREDATARR_HOST_IP=192.168.1.20
PREDATARR_SECRET_KEY=<64-hex-characters>
PREDATARR_ADMIN_PASSWORD=<choose-a-password>
```

| Setting | What to put there |
|---|---|
| `PREDATARR_IMAGE` | A version tag, so that you decide when to [upgrade](https://github.com/RayvenClaw/predatarr/wiki/Upgrading). `:latest` always follows the newest release. |
| `PREDATARR_HOST_IP` | The address of this machine. The port is published there and the certificate is made valid for it. Leave it out to reach predatarr from this machine only. |
| `PREDATARR_SECRET_KEY` | The output of `openssl rand -hex 32`. It encrypts every API key and password predatarr stores. |
| `PREDATARR_ADMIN_PASSWORD` | 12 to 256 characters, for the first user, `admin`. It is read only while no user exists. |

> [!IMPORTANT]
> Keep a copy of the secret key somewhere else. It is in none of predatarr's backups. Without it, every stored key and password has to be entered again.

## 2. Start it

```sh
docker compose up -d
```

Open `https://192.168.1.20:9797` (your address, and **https**). The browser warns once, because predatarr made its own certificate. Accept it, or [trust the certificate](https://github.com/RayvenClaw/predatarr/wiki/HTTPS-and-the-phone-app) to end the warning for good. Sign in as `admin`.

Go on with [First steps](https://github.com/RayvenClaw/predatarr/wiki/First-steps).

## If it does not start

`docker compose logs predatarr` names the setting that is missing or wrong. More under [Troubleshooting](https://github.com/RayvenClaw/predatarr/wiki/Troubleshooting).

## Good to know

- **Two volumes.** `/data` holds the database, certificates and snapshots. `/offline` holds only videos you choose to keep from the [NZB library](https://github.com/RayvenClaw/predatarr/wiki/NZB-library), and stays empty until then. If you use a host folder for either, make it writable for uid `65532`.
- **Radarr and Sonarr on the same machine.** Inside the container, `localhost` is predatarr itself. Use the machine's address, or the container's name when they share a Docker network.
- **Locked down.** The container runs without root, without capabilities and with a read-only file system. The image has no shell, so run [commands](https://github.com/RayvenClaw/predatarr/wiki/Configuration#commands) as `docker exec predatarr /predatarr …`.

To build the image yourself or run it without Compose, see the [quickstart](https://github.com/RayvenClaw/predatarr/blob/main/docs/quickstart.md).
