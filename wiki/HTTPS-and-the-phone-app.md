Browsers need https to sign in from another machine, so predatarr serves it itself.

| Way | What to do |
|---|---|
| predatarr's own certificate (the default) | Nothing. Trust it once per device, below, to end the browser's warning. |
| Your own certificate | Set `PREDATARR_TLS_CERT_FILE` and `PREDATARR_TLS_KEY_FILE` (PEM). A renewed one is loaded without a restart. |
| A reverse proxy | See [Reverse proxy](https://github.com/RayvenClaw/predatarr/wiki/Reverse-proxy). |

The generated certificate is valid for `localhost`, the address in `PREDATARR_HOST_IP`, the host of `PREDATARR_PUBLIC_ORIGIN` and the names in `PREDATARR_TLS_HOSTS`. To open predatarr by a name, add it there:

```sh
PREDATARR_TLS_HOSTS=predatarr.lan
```

## Install it on a phone

For Android there is also [an app of its own](https://github.com/RayvenClaw/predatarr/wiki/Android-app), which needs no certificate installed. This section is about the website as an app, on any phone.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/phone-dark.webp">
  <img src="https://raw.githubusercontent.com/RayvenClaw/predatarr/main/docs/screenshots/phone-light.webp" alt="predatarr on a phone: the dashboard, the library and a movie's page" width="100%">
</picture>

A browser offers to install predatarr only when it trusts the certificate. On the phone, open **Settings → System → Install as an app** and follow the steps for your device.

**Android**
1. Download the certificate from that page.
2. In Android's Settings, search for *CA certificate* and install the file.
3. Reload predatarr and choose **Install predatarr**.

Android will say from then on that the network may be monitored. It says so for any certificate a user adds.

**iPhone and iPad**
1. Download the certificate in Safari.
2. Install the profile under *General → VPN & Device Management*.
3. Turn it on under *General → About → Certificate Trust Settings*.
4. In Safari, choose Share → *Add to Home Screen*.

To be sure the certificate was not swapped on the way, compare its SHA-256 fingerprint on the page with the one in the server's log. The certificate authority can sign only for predatarr's own names. If you add a name it does not cover, a new one is made at the next start and each device has to trust that one.

The installed app keeps no data and needs your server, like the website.
