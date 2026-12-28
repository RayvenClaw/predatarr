# Users, sign-in and keys

There is no default password and no way in without signing in. The first user is made from
`PREDATARR_ADMIN_PASSWORD` or on the command line ([configuration](configuration.md)).

## Users and viewers

**Settings → Users and keys.** An administrator can do everything. A **viewer** can watch the
[NZB library](streaming.md#the-nzb-library) and look after their own sign-in, and nothing else, so the player can be
shared with a household. Changing a role ends the user's sessions. The last administrator cannot be removed.

Five wrong passwords lock a name from that address for 15 minutes. **Settings → Account** lists the devices you are
signed in on and can sign the others out. Sign-ins and changes are recorded in **Settings → System → Audit log**.

Behind a login of your own, such as Authelia or Authentik, see [forward auth](reverse-proxy.md#forward-auth).

## Two-factor sign-in

**Settings → Account → Two-factor sign-in** adds a code from an authenticator app after the password. Confirm your
password, scan the QR code and enter the six digits. predatarr then shows ten recovery codes, once: each signs you in
a single time if you lose the app. Keep the server's clock right, because a code is good for about a minute.

Five wrong codes in a row stop codes for that account for 15 minutes, whichever address they came from. If you lost
both the app and the recovery codes, run this on the server:

```sh
docker compose -f compose.deploy.yaml exec predatarr /predatarr user reset-2fa admin
```

Turning it on signs out your other sessions. API keys keep working. With forward auth, second factors belong to
your proxy.

## Passkeys

**Settings → Account → Passkeys** adds your device as a way to sign in, with its fingerprint, face or PIN instead of
the password and the code. The password keeps working, so a lost device locks nobody out; remove its passkey in the
same place.

Browsers allow passkeys only for a site name and only with a certificate they trust. Opened by IP address
(`https://192.168.1.10:9797`) there is no passkey button. Give predatarr a name with `PREDATARR_TLS_HOSTS` or
`PREDATARR_PUBLIC_ORIGIN`, and [trust its certificate](https.md). A passkey works under the name it was added at.

## API keys

**Settings → Users and keys → API keys** makes keys for scripts, sent as `X-Api-Key`. A key can be read-only and can
expire. The whole API is described there too, once you are signed in.

```sh
curl -sS --cacert ca.pem -H "X-Api-Key: $KEY" https://predatarr:9797/api/v1/stats/history
```

(`ca.pem` is predatarr's certificate authority, from `<data dir>/tls/`.)

The [Android app](android.md) makes a key of its own when you sign in, named *Android app (your phone)*. Deleting it signs
the phone out.

## AI keys

An AI agent that helps you debug can read predatarr directly. **AI keys** makes a key that is shown once and can be
revoked. The agent sends it to `GET /api/v1/ai`, which lists what it can read: the problems predatarr sees itself,
settings, sync and hunt state, indexer errors, queue decisions, history and logs.

```sh
curl -sS --cacert ca.pem -H "Authorization: Bearer $AI_KEY" https://predatarr:9797/api/v1/ai/overview
```

The key opens nothing else and changes nothing. It never sees a stored key or password, and what looks like one in a
log line is replaced by `[redacted]`. The details: [specs/ai-api.md](specs/ai-api.md).
