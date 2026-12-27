There is no way into predatarr without signing in.

## Users and viewers

**Settings → Users and keys.**

| Role | Can |
|---|---|
| Administrator | everything |
| Viewer | watch the [NZB library](https://github.com/RayvenClaw/predatarr/wiki/NZB-library) and manage their own sign-in |

Five wrong passwords lock that name from that address for 15 minutes. **Settings → Account** lists the devices you are signed in on and can sign the others out. Changes are recorded in **Settings → System → Audit log**.

To use Authelia or Authentik instead, see [Reverse proxy](https://github.com/RayvenClaw/predatarr/wiki/Reverse-proxy#signing-in-through-the-proxy).

## Two-factor sign-in

**Settings → Account → Two-factor sign-in.** Scan the QR code with an authenticator app and enter the six digits. predatarr shows ten recovery codes, once. Keep them: each signs you in a single time if you lose the app.

The server's clock has to be right, because a code is good for about a minute.

## Passkeys

**Settings → Account → Passkeys** lets you sign in with a fingerprint, face or PIN. The password keeps working.

Browsers allow passkeys only for a **name** and with a certificate they **trust**. Opened by an IP address, there is no passkey button. So:

1. Give predatarr a name, such as `PREDATARR_TLS_HOSTS=predatarr.lan`.
2. [Trust its certificate](https://github.com/RayvenClaw/predatarr/wiki/HTTPS-and-the-phone-app).
3. Open it by that name and add the passkey. It works only under that name.

## Locked out

| Lost | Run on the server |
|---|---|
| The password | `docker compose exec predatarr /predatarr user passwd NAME` |
| The authenticator and the recovery codes | `docker compose exec predatarr /predatarr user reset-2fa NAME` |
| A device with a passkey | `docker compose exec predatarr /predatarr user remove-passkeys NAME` |
