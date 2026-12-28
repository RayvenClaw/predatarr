A native app for Android 10 and newer, as a remote control for your own predatarr. It speaks with your server and with nobody else, has no ads and collects nothing.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/android-dark.webp">
  <img src="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/android-light.webp" alt="The Android app: the start page, downloads to review, and what an episode falls short of" width="100%">
</picture>

| Page | What it is for |
|---|---|
| Home | What falls short, what waits for you, problems, and how each Sonarr and Radarr is doing |
| Findings | Files that fall short of their target, and why; hunt, ignore or start over, one or several at once |
| Downloads | Approve or dismiss what predatarr proposes, and import or remove what is in the queue |
| Library | Movies and series, with their files, seasons and episodes |
| Add | A movie or series, a release from your indexers, and the upcoming titles to approve |

Targets, indexers, users and the other settings stay in the web interface, and so does the player. The app opens them in the browser.

## Install it

Download `predatarr-vX.Y.Z.apk` from the [latest release](https://github.com/RayvenClaw/predatarr/releases/latest) on the phone and open it. Android asks once whether your browser may install apps. A newer version installs over the old one and keeps the sign-in. The file `.apk.sha256` beside it holds its checksum.

## Connect it

1. Type the address you use in the browser, such as `https://192.168.1.10:9797`. A path works too. The app connects over https only.
2. If the phone does not know the certificate, which is so for predatarr's own, the app shows its SHA-256 fingerprint. Compare it with the one your computer's browser shows for the certificate, or with the server's:

   ```sh
   openssl x509 -noout -fingerprint -sha256 -in <data dir>/tls/cert.pem
   ```

   The app remembers the certificate's key, so a renewed certificate does not ask again, and it never sends anything to a server with another one. Nothing has to be installed in Android's settings.
3. Sign in as an administrator, with the second step if you use one. The password is used once and not kept: the app makes itself an API key named *Android app (your phone)*, and keeps it encrypted.

Behind a proxy that signs people in, choose **Use an API key instead** and paste a key from **Settings → Users and keys**. A read-only key is enough to look at everything. The proxy has to let `/api/` through without its own sign-in page.

**Sign out** deletes the app's key. If the phone is lost, delete the key under **Settings → Users and keys**.

## Notifications

They are off until you turn them on under **Settings → Notifications**: downloads to review, new problems and upcoming titles. The app asks your server about twice an hour while the phone is online, so nothing goes through Google, and a message can come late. For messages at once, use a [notification channel](https://github.com/RayvenClaw/predatarr/wiki/Notifications-and-media-servers).

## Away from home

The app needs to reach the server, for example through your VPN or a [reverse proxy](https://github.com/RayvenClaw/predatarr/wiki/Reverse-proxy).
