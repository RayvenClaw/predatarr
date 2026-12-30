# predatarr documentation

For people who run predatarr. A tour with pictures is in the [README](../README.md).

## Set up

| Page | What it covers |
|---|---|
| [Quickstart](quickstart.md) | Run it with Docker Compose, sign in, connect Sonarr and Radarr |
| [Unraid](unraid.md) | Install it from Community Apps |
| [Configuration](configuration.md) | Every environment variable and command |
| [HTTPS and the phone app](https.md) | Certificates, and installing predatarr on a phone |
| [The Android app](android.md) | Installing it, connecting it to your server, notifications |
| [Reverse proxy and forward auth](reverse-proxy.md) | nginx, Caddy, Traefik, Authelia, Authentik |

## Hunt

| Page | What it covers |
|---|---|
| [Targets and findings](targets.md) | What a good file has, and what falls short |
| [Hunting](hunting.md) | Limits, order, quiet hours, upgrade loops, languages nobody released, history and forecast |
| [The download queue](downloads.md) | Importing better downloads, removing failed and stalled ones |
| [Subtitles through Bazarr](subtitles.md) | Fetching only the subtitle |
| [Radarr and Sonarr](radarr-sonarr.md) | Connecting them, webhook, language formats, delay, health, taking it all back |
| [Music, books and Whisparr](more-apps.md) | Lidarr, Readarr, Chaptarr and Whisparr: what works, and how to set it up |

## Find and watch

| Page | What it covers |
|---|---|
| [The library](library.md) | Browsing it, adding titles, film series, storage |
| [Upcoming titles](discovery.md) | Announced anime, series and films |
| [Indexers](indexers.md) | Replacing Prowlarr, limits, request log, manual search |
| [Language titles](language-titles.md) | Finding and renaming releases with a translated title |
| [Release filter](release-filter.md) | Leaving out what Radarr and Sonarr would reject |
| [Player and NZB library](player.md) | Downloading releases to the server, watching them, what plays |

## Run

| Page | What it covers |
|---|---|
| [Users, sign-in and keys](accounts.md) | Viewers, two-factor sign-in, passkeys, API and AI keys |
| [Connections](connections.md) | Notifications, media servers, download clients, proxies and VPNs |
| [Backups](backups.md) | Scheduled snapshots, downloads, restore, key rotation |
| [Upgrading and rolling back](upgrading.md) | What happens at an upgrade, and how to go back |
| [Troubleshooting](troubleshooting.md) | Health checks, the status page, logs, common failures |

## How it works

| Page | What it covers |
|---|---|
| [Specification](SPEC.md) | The rules predatarr follows, and why |
| [Feature specifications](specs/) | One file per feature, with the decisions behind it |
| [Design](design/DESIGN.md) | How the interface looks and behaves |
| [Development](development.md) | Building, testing, releasing |

The API is described by the OpenAPI document and a readable reference, both under **Settings → Users and keys** once
you are signed in.
