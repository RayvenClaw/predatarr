Almost everything is set in the web interface. A few things have to be known at the start and are environment variables, which go into `.env`. After a change, run `docker compose up -d`.

A wrong value stops the start with a message that names the variable.

## The variables most people need

| Variable | Default | What it does |
|---|---|---|
| `PREDATARR_SECRET_KEY` | **required** | 64 hex characters. Encrypts stored keys and passwords. |
| `PREDATARR_ADMIN_PASSWORD` | unset | The first user's password, read only while no user exists |
| `PREDATARR_PUBLIC_ORIGIN` | unset | How people reach predatarr, such as `https://predatarr.lan:9797`. Used for links in notifications and behind a proxy. |
| `PREDATARR_TLS_HOSTS` | unset | More names or addresses for the generated certificate, separated by commas |
| `PREDATARR_TLS_CERT_FILE`, `PREDATARR_TLS_KEY_FILE` | unset | Your own certificate and key |
| `PREDATARR_TLS` | `auto` | `off` serves plain http, for use behind a proxy |
| `PREDATARR_TRUSTED_PROXIES` | empty | Addresses or networks of your [reverse proxy](https://github.com/RayvenClaw/predatarr/wiki/Reverse-proxy) |
| `PREDATARR_AUTH_MODE` | `local` | `proxy` leaves signing in to the reverse proxy |
| `PREDATARR_EXTRA_CA_FILE` | unset | More certificate authorities to trust, for a Radarr behind a private one |
| `PREDATARR_CONTACT` | unset | An address or URL sent to Wikimedia, which asks for one. Only for Wikidata. |
| `PREDATARR_LOG` | `info` | `error`, `warn`, `info`, `debug` or `trace` |
| `PREDATARR_MIGRATION_SNAPSHOTS` | `2` | Copies of the database kept from before [upgrades](https://github.com/RayvenClaw/predatarr/wiki/Upgrading) |

`PREDATARR_IMAGE`, `PREDATARR_HOST_IP` and `PREDATARR_OFFLINE_PATH` are read by the Compose file, not by predatarr.

**[Every variable, with its exact rules](https://github.com/RayvenClaw/predatarr/blob/main/docs/configuration.md#environment-variables)** is in the documentation.

## Commands

Run them in the running container:

```sh
docker compose exec predatarr /predatarr user list
```

| Command | What it does |
|---|---|
| `user list` | List the users |
| `user add NAME` | Create a user. The password is read from standard input. |
| `user passwd NAME` | Set a new password and end the user's sessions |
| `user role NAME admin` or `viewer` | Change what a user may do |
| `user reset-2fa NAME` | Turn two-factor sign-in off for someone who lost their codes |
| `user remove-passkeys NAME` | Remove a user's passkeys, for a lost device |

These need predatarr stopped. Use `docker compose stop predatarr`, then `docker compose run --rm predatarr COMMAND`:

| Command | What it does |
|---|---|
| `restore SNAPSHOT` | Put a [snapshot](https://github.com/RayvenClaw/predatarr/wiki/Backups) in place of the database |
| `rekey` | Move the stored secrets to a [new secret key](https://github.com/RayvenClaw/predatarr/wiki/Backups#changing-the-secret-key) |
| `detach INSTANCE` | Show what predatarr wrote into that Radarr or Sonarr. With `--yes` it takes it back. |

The rest are in the [full list](https://github.com/RayvenClaw/predatarr/blob/main/docs/configuration.md#commands).
