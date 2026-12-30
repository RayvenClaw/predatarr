# The Android app

A native app for Android 10 and newer, for your own predatarr. It has every page of the web interface, speaks with your
server and with nobody else, has no ads and collects nothing.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="screenshots/android-dark.webp">
  <img src="screenshots/android-light.webp" alt="The Android app: the start page, downloads to review, and what an episode falls short of" width="100%">
</picture>

The bar at the bottom leads to Home, Findings, Downloads and Library, and its **+** adds a movie or series, finds a
release or opens the upcoming titles. The button with the lines, at the top, opens **All pages**, with a search over
pages, instances, targets and titles:

| Group | Pages |
|---|---|
| Media | Library, NZB library, moments, storage, streams |
| Upgrades | Findings, why stuck, targets, activity, history |
| Downloads | Downloads to review and the queue, quality claims |
| Discover | Add a movie or series, film series, upcoming, discovery rules |
| Indexing | Indexers, manual search, index sync, release filter, language titles, cache, statistics, request log, client keys, Prowlarr import |
| Setup | Instances with all their settings, account, connections, users and keys, backups, system, logs, and the app itself |

The [NZB library](specs/nzb-library.md) is a tab of **Library**: watch, sort, send on or download what you have saved.

## Show only what you use

Behind the gear, under **The app → What it shows**:

- **Home page**: switch off any part of it, such as *Continue watching*, the shortcuts or *Latest in the library*.
  **Edit this page**, at its end, leads there too.
- **Pages**: hide pages you do not use, such as *Moments*. They leave the bar at the bottom, the list of all pages, the
  tabs of the library, the shortcuts and the **+**. The search in **All pages** still finds them.
- **Opens with**: Home, Findings, Downloads or Library.

This is kept on the phone. It changes nothing on the server or in the web interface.

## Watch

The player is the app's own. It plays what is on the server from the NZB library, with audio tracks, subtitles
and their look, chapters, moments, speed, a picture in a corner of the screen, and the same Anime4K and FidelityFX
shaders as the web interface. Tap twice at the side to jump ten seconds.

## What needs a browser

- **Adding a passkey**: a passkey belongs to a web address. Renaming and removing one works in the app.
- **Casting with Google Cast**: the app has no Google services in it. The player gives you a link that a TV or another
  player can open.
- **Signing in as a viewer**: the app needs an administrator or an API key, and a viewer may not make one.

For a password, the second step and passkeys, the app asks for your password again, as the server does not let a key
change them.

## Install it

Download `predatarr-vX.Y.Z.apk` from the [latest release](https://github.com/RayvenClaw/predatarr/releases/latest) on
the phone and open it. Android asks once whether your browser may install apps. A newer version installs over the old
one and keeps the sign-in. The file `.apk.sha256` beside it holds its checksum.

## Connect it

1. Type the address you use in the browser, such as `https://192.168.1.10:9797`. A path works too. The app connects over
   https only.
2. If the phone does not know the certificate, which is so for predatarr's own, the app shows its SHA-256 fingerprint.
   Compare it with the one your computer's browser shows for the certificate, or with the server's:

   ```sh
   openssl x509 -noout -fingerprint -sha256 -in <data dir>/tls/cert.pem
   ```

   The app remembers the certificate's key, so a renewed certificate does not ask again, and it never sends anything
   to a server with another one. Nothing has to be installed in Android's settings.
3. Sign in as an administrator, with the second step if you use one. The password is used once and not kept: the app
   makes itself an API key named *Android app (your phone)*, and keeps it encrypted.

Behind a proxy that signs people in, choose **Use an API key instead** and paste a key from **Settings → Users and keys**. A
read-only key is enough to look at everything. The proxy has to let `/api/` through without its own sign-in page.

**Sign out** deletes the app's key. If the phone is lost, delete the key under **Settings → Users and keys**.

## Notifications

They are off until you turn them on under **The app → Notifications**, behind the gear: downloads to review, new problems and upcoming titles.
The app asks your server about twice an hour while the phone is online, so nothing goes through Google, and a message
can come late. For messages at once, use a [notification channel](connections.md).

## New versions

**Settings → Updates** shows what is new, and lets your server [check for new versions](upgrading.md#hear-of-new-versions). When
one is out, the start page says so, and the page leads to the APK. The app itself asks nobody but your server.

## Away from home

The app needs to reach the server, for example through your VPN or a [reverse proxy](reverse-proxy.md).
