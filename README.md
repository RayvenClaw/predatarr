<h1 align="center">
  <img src="web/public/favicon.svg" width="72" height="72" alt=""><br>
  predatarr
</h1>

<p align="center">
  Finds the movies and episodes in Radarr and Sonarr that lack the audio language, subtitles or quality you want,
  and hunts for better files until they are right.
</p>

<p align="center">
  <a href="docs/quickstart.md">Quickstart</a> ·
  <a href="docs/README.md">Documentation</a> ·
  <a href="https://github.com/RayvenClaw/predatarr/wiki">Wiki</a> ·
  <a href="docs/configuration.md">Configuration</a> ·
  <a href="docs/troubleshooting.md">Troubleshooting</a> ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/dashboard-dark.webp">
    <img src="docs/screenshots/dashboard-light.webp" alt="The dashboard: what needs a decision, and for each Radarr and Sonarr how many files meet their target and how far the hunt is" width="100%">
  </picture>
</p>

Radarr and Sonarr know whether a file is there and how good its quality is. They do not go back and look for the film
that still has no German audio, or the season that came without subtitles. predatarr does. You say what a good file
has, in any language. It compares your whole library with that, asks Radarr and Sonarr to search for what falls short,
a few titles at a time, and checks that the new file really fixed it.

Around that it also looks after the download queue, the indexers and what is coming, shows the whole library in one
place, and downloads Usenet releases that you can watch in the browser.

## What it can do

<table>
  <tr>
    <td width="50%" valign="top">
      <a href="docs/targets.md#findings"><picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/findings-dark.webp">
        <img src="docs/screenshots/findings-light.webp" alt="The Findings page: movies and episodes below their target, with the languages in each file" width="100%">
      </picture></a>
      <p><b><a href="docs/targets.md#findings">See what is wrong, and why</a></b><br>
      Every movie and episode is checked by the tracks that are really in the file. A finding says what is missing and
      what was tried.</p>
    </td>
    <td width="50%" valign="top">
      <a href="docs/targets.md"><picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/target-dark.webp">
        <img src="docs/screenshots/target-light.webp" alt="The target editor with two alternatives and a live preview" width="100%">
      </picture></a>
      <p><b><a href="docs/targets.md">Say what a good file has</a></b><br>
      German audio, or else the original with German subtitles: a target takes several answers. A live preview shows what
      it means for your library.</p>
    </td>
  </tr>
  <tr>
    <td valign="top">
      <a href="docs/downloads.md"><picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/downloads-dark.webp">
        <img src="docs/screenshots/downloads-light.webp" alt="The Downloads page with three proposals to approve or dismiss" width="100%">
      </picture></a>
      <p><b><a href="docs/downloads.md">Clear the download queue</a></b><br>
      Imports a finished download that Radarr called no upgrade, if it can show that the file is better, and removes what
      failed or stalled. You approve each step, or let it run.</p>
    </td>
    <td valign="top">
      <a href="docs/hunting.md"><picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/history-dark.webp">
        <img src="docs/screenshots/history-light.webp" alt="The History page: findings going down over a month" width="100%">
      </picture></a>
      <p><b><a href="docs/hunting.md">Let it hunt, within limits</a></b><br>
      Searches keep to limits, go first where they are likely to work, and stop where nothing was ever released. Charts
      show what came of them.</p>
    </td>
  </tr>
  <tr>
    <td valign="top">
      <a href="docs/indexers.md"><picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/search-dark.webp">
        <img src="docs/screenshots/search-light.webp" alt="Manual search with releases from four indexers in one table" width="100%">
      </picture></a>
      <p><b><a href="docs/indexers.md">Keep all indexers in one place</a></b><br>
      predatarr can take over from Prowlarr for Newznab and Torznab indexers. A cache makes daily limits last, and one
      search by hand asks them all.</p>
    </td>
    <td valign="top">
      <a href="docs/language-titles.md"><picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/request-dark.webp">
        <img src="docs/screenshots/request-light.webp" alt="One search release by release: which were renamed, sent on or filtered out, and why" width="100%">
      </picture></a>
      <p><b><a href="docs/language-titles.md">Find releases with a translated title</a></b><br>
      Searches by the other titles too, and renames what it finds so that Radarr and Sonarr understand it. A
      <a href="docs/release-filter.md">filter</a> leaves out what they would reject anyway.</p>
    </td>
  </tr>
  <tr>
    <td valign="top">
      <a href="docs/player.md"><picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/watch-dark.webp">
        <img src="docs/screenshots/watch-light.webp" alt="The player with subtitles, chapters and a picture of the scene under the pointer" width="100%">
      </picture></a>
      <p><b><a href="docs/player.md">Watch what you downloaded</a></b><br>
      Download Usenet releases to the server and watch them in the browser, with subtitles, chapters and pictures on the
      seek bar. A library keeps them.</p>
    </td>
    <td valign="top">
      <a href="docs/discovery.md"><picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/upcoming-dark.webp">
        <img src="docs/screenshots/upcoming-light.webp" alt="The Upcoming page: announced anime with covers and start dates" width="100%">
      </picture></a>
      <p><b><a href="docs/discovery.md">Know what is coming</a></b><br>
      Rules pick announced anime, series and films. You tick what goes to Sonarr or Radarr, or let it be added.</p>
    </td>
  </tr>
  <tr>
    <td valign="top">
      <a href="docs/library.md"><picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/library-dark.webp">
        <img src="docs/screenshots/library-light.webp" alt="The library as a grid of posters" width="100%">
      </picture></a>
      <p><b><a href="docs/library.md">Browse the whole library</a></b><br>
      Every Radarr and Sonarr in one place: files and languages, episodes that do not match their season, missing parts of
      film series, and what fills the disks.</p>
    </td>
    <td valign="top">
      <a href="docs/https.md#install-it-on-a-phone"><picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/phone-dark.webp">
        <img src="docs/screenshots/phone-light.webp" alt="predatarr on a phone: dashboard, library and a movie's page" width="100%">
      </picture></a>
      <p><b><a href="docs/https.md#install-it-on-a-phone">Use it on the phone</a></b><br>
      Every page works on a small screen, and predatarr installs like an app. For Android there is also
      <a href="docs/android.md">an app of its own</a>.</p>
    </td>
  </tr>
</table>

And also:

- **[Radarr and Sonarr set up for your language](docs/radarr-sonarr.md)**: custom formats, a delay for the wanted
  language, a webhook, their health checks, and one button that takes it all back.
- **[Missing subtitles through Bazarr](docs/subtitles.md)**, without downloading the file again.
- **[Connections](docs/connections.md)**: notifications by ntfy, webhook or email; Jellyfin, Emby and Plex; SABnzbd and
  NZBGet; proxies, WireGuard and OpenVPN.
- **[Users and viewers, two-factor sign-in and passkeys](docs/accounts.md)**, or the login of your
  [reverse proxy](docs/reverse-proxy.md).
- **[Backups](docs/backups.md)** on a schedule, and a [read-only key](docs/accounts.md#ai-keys) for an AI agent that
  helps you debug.

The pictures show the real interface with a library made up for them.

## Get started

You need Docker with Compose, and Radarr 5 or Sonarr 4 (or newer), or one of
[the other apps](docs/more-apps.md) it works with. Make a folder for predatarr and put these two
files in it.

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
    # Everything else in .env reaches predatarr as well (docs/configuration.md).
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
# The image to run: the newest release. Put a version tag such as :v6.0.0 here to decide when to upgrade.
PREDATARR_IMAGE=ghcr.io/rayvenclaw/predatarr:latest

# The address of this machine. The port is published there and the generated certificate is valid for it.
# 127.0.0.1 keeps predatarr reachable from this machine only.
PREDATARR_HOST_IP=192.168.1.20

# Encrypts every API key and password predatarr stores: 64 hex characters, made with `openssl rand -hex 32`.
# Keep a copy somewhere else. Without it, every stored key and password has to be entered again.
PREDATARR_SECRET_KEY=<64-hex-characters>

# The password of the first user, admin (12 to 256 characters). Read only while no user exists.
PREDATARR_ADMIN_PASSWORD=<choose-a-password>

# Optional:
# PREDATARR_PUBLIC_ORIGIN=https://predatarr.lan:9797   # how you open it; unset: taken from the address you type
# PREDATARR_TLS_HOSTS=predatarr.lan                     # more names for the generated certificate
# PREDATARR_OFFLINE_PATH=/mnt/disk/predatarr-offline    # a host folder for videos kept on the server (chown 65532:65532)
# PREDATARR_CONTACT=you@example.org                     # sent to Wikimedia, whose policy asks for one
# PREDATARR_LOG=info
```

Fill in the two secrets, then start it:

```sh
docker compose up -d
```

To upgrade later, run `docker compose pull && docker compose up -d`; predatarr keeps a copy of its database from
before the upgrade ([Upgrading](docs/upgrading.md)).

Open `https://<PREDATARR_HOST_IP>:9797`, accept its certificate once and sign in as `admin`. Then connect a Radarr or
Sonarr and make a target; the dashboard walks you through it. The [quickstart](docs/quickstart.md) covers the rest:
building the image yourself, installing the certificate, and running it without Compose. On Unraid, use the
[template](docs/unraid.md) instead. Every other setting is in [Configuration](docs/configuration.md).

You can start carefully. Nothing is searched before an instance has a target. Whatever writes into Radarr or Sonarr is
off until you switch it on, and most features can first only propose or record what they would do.

## Documentation

| | Pages |
|---|---|
| **Set up** | [Quickstart](docs/quickstart.md) · [Unraid](docs/unraid.md) · [Configuration](docs/configuration.md) · [HTTPS and the phone app](docs/https.md) · [Android app](docs/android.md) · [Reverse proxy](docs/reverse-proxy.md) |
| **Hunt** | [Targets and findings](docs/targets.md) · [Hunting](docs/hunting.md) · [Download queue](docs/downloads.md) · [Subtitles](docs/subtitles.md) · [Radarr and Sonarr](docs/radarr-sonarr.md) · [Music, books and Whisparr](docs/more-apps.md) |
| **Find and watch** | [Library](docs/library.md) · [Upcoming titles](docs/discovery.md) · [Indexers](docs/indexers.md) · [Language titles](docs/language-titles.md) · [Release filter](docs/release-filter.md) · [Player and NZB library](docs/player.md) |
| **Run** | [Users, sign-in and keys](docs/accounts.md) · [Notifications, media servers, proxies](docs/connections.md) · [Backups](docs/backups.md) · [Upgrading](docs/upgrading.md) · [Troubleshooting](docs/troubleshooting.md) |
| **How it works** | [Specification](docs/SPEC.md) · [Feature specifications](docs/specs/) · [Design](docs/design/DESIGN.md) · [Development](docs/development.md) |

## What it does not do

- It does not pick releases for the hunt. Radarr and Sonarr do, by their own profiles.
- It never deletes a movie, a series or a library file.
- For Lidarr, Readarr, Chaptarr and Whisparr it looks for missing items and low quality. What works by languages and release
  names is for Radarr and Sonarr.
- It does not scrape trackers. Indexers that exist only as Prowlarr definitions, and FlareSolverr, are not supported.
- It cannot be opened without signing in.

## Responsible AI disclosure

Much of this repository was written with the help of AI coding tools. Most of the critical code, such as sign-in,
keys and secrets, and anything that writes into Radarr, Sonarr or the file system, was reviewed by hand, to the best
of my ability. Not every line was. If something looks wrong, please say so, as described under
[Contributing](#contributing), or privately through [SECURITY.md](SECURITY.md) if it affects security.

## Contributing

Ideas, bug reports and changes are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) says what a change should look like,
and [Development](docs/development.md) how to build, test and release. Please report security problems privately, as
[SECURITY.md](SECURITY.md) describes.

## License

Copyright (C) 2026 the predatarr authors

predatarr is free software: you can redistribute it and/or modify it under the terms of the
[GNU General Public License, version 3](LICENSE) (`GPL-3.0-only`). It comes WITHOUT ANY WARRANTY; see the license
for details.

Code and tables taken from other projects are listed in [THIRD-PARTY.md](THIRD-PARTY.md). The image carries the
license texts of everything it contains: `/licenses` in the image, and `licenses.txt` in the GUI (Settings → Status).
