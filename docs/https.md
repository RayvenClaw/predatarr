# HTTPS and the phone app

Browsers on other machines need https, because the sign-in cookie is only sent over it. predatarr serves https
itself. There are three ways:

| Way | What to do |
|---|---|
| predatarr's own certificate (the default) | Nothing. It is made on the first start. Trust it once per device, below, and the browser's warning is gone. |
| Your own certificate | Set `PREDATARR_TLS_CERT_FILE` and `PREDATARR_TLS_KEY_FILE` (PEM). A renewed one is loaded without a restart. |
| A reverse proxy | Set `PREDATARR_TLS=off` or keep https behind it; see [reverse proxy](reverse-proxy.md). |

The generated certificate is valid for `localhost`, the bind address, the host of `PREDATARR_PUBLIC_ORIGIN` and the
names in `PREDATARR_TLS_HOSTS`, comma-separated. With `compose.deploy.yaml` the address in `PREDATARR_HOST_IP` is
among them. It is issued by a small certificate authority that predatarr keeps in `<data dir>/tls/` and that can sign
for those names only.

## Install it on a phone

For Android there is also [an app of its own](android.md), which needs no certificate installed. This section is
about installing the website, which works on any phone.

<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="screenshots/phone-dark.webp">
    <img src="screenshots/phone-light.webp" alt="predatarr on a phone: the dashboard, the library and a movie's page" width="100%">
  </picture>
</p>

predatarr can be installed to the home screen and opens in its own window. Browsers offer that only when they trust
the certificate. Open **Settings → System → Install as an app** on the phone, click past the warning to get there, and
follow the steps for your device. They come down to:

- **Android**: download the certificate, then search for *CA certificate* in Android's Settings and install the file.
  Reload, and choose **Install predatarr**. From then on Android says that the network may be monitored; it does so for
  any certificate a user adds.
- **iPhone, iPad**: download the certificate in Safari, install the profile under *General → VPN & Device Management*,
  turn it on under *General → About → Certificate Trust Settings*, then Share → *Add to Home Screen*.

The phone must reach predatarr at an address the certificate names. If you add a name the certificate authority does
not cover, a new authority is made at the next start, and devices need that one. To be sure the download was not
swapped on the way, compare the SHA-256 fingerprint on the page with the one in the server's log. With a certificate
the phone already trusts, none of this is needed.

The installed app keeps no data: it needs your server like the website does.
