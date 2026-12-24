# Configuration

predatarr reads a few environment variables at start. Everything else (instances, targets, indexers,
Usenet providers, limits, notifications) is set in the web interface and stored in the database.

With `compose.deploy.yaml` the variables go into the `.env` beside it, which passes them all on.

A variable that is set but empty counts as unset. A wrong value stops the start with a message that
names the variable and the rule, never the value.

## Environment variables

| Variable | Default | What it does |
|---|---|---|
| `PREDATARR_SECRET_KEY` or `PREDATARR_SECRET_KEY_FILE` | none, **required** | 64 hex characters (32 bytes), inline or the path of a file holding them; not both. Encrypts every stored API key and password. Make one with `predatarr gen-key`. Keep a copy somewhere other than the data volume. |
| `PREDATARR_SECRET_KEY_PREVIOUS` or `_FILE` | unset | The key the data is sealed under now, while you move to a new `PREDATARR_SECRET_KEY`. Values sealed under it still open; `predatarr rekey` moves them. Remove it afterwards. See [Backups](backups.md#changing-the-secret-key). |
| `PREDATARR_DATA_DIR` | `/data` | The directory for the database, certificates and snapshots. Must exist and be writable by the user predatarr runs as (uid 65532 in the image). |
| `PREDATARR_OFFLINE_DIR` | `<data dir>/offline` | Where library entries kept on the server are stored: encrypted videos, so it can grow large. It may be a mount of its own (`compose.deploy.yaml` uses `/offline`), must be writable by the same user, and belongs to one installation only. |
| `PREDATARR_BIND` | `127.0.0.1:9797`; the image sets `0.0.0.0:9797` | The address and port to listen on. |
| `PREDATARR_ADMIN_USER` | `admin` | The name of the first user, created from the password below. |
| `PREDATARR_ADMIN_PASSWORD` or `_FILE` | unset | The first user's password (12 to 256 characters), read only while no user exists. Alternatively run `predatarr user add NAME`. |
| `PREDATARR_AUTH_MODE` | `local` | `local`: users sign in with a password. `proxy`: a reverse proxy signs users in and tells predatarr who they are ([guide](reverse-proxy.md#forward-auth)). |
| `PREDATARR_TRUSTED_PROXIES` | empty | Comma-separated IPs or CIDRs (at most 64) of your reverse proxies. Required with `proxy` mode. In any mode, a request from one of these has its client address read from `X-Forwarded-For` (the nearest entry that is not a listed proxy), which the login throttle and the audit log use. |
| `PREDATARR_PROXY_USER_HEADER` | `Remote-User` | In `proxy` mode, the header that carries the user name. It may not be `Authorization`, `Content-Type`, `Cookie`, `Host`, `Origin`, `X-Api-Key` or `X-Forwarded-For`. |
| `PREDATARR_PUBLIC_ORIGIN` | unset | `https://host[:port]`, how users reach predatarr. Used for links in notifications, and its host is added to the generated certificate. Unset: taken from the `Host` header. A browser request that changes something must come from this origin (or from the request's own host). |
| `PREDATARR_BASE_PATH` | `/` | Serve under a path such as `/predatarr` (`^/[a-z0-9_/-]{0,64}$`, no `//`), for a proxy that does not strip it. |
| `PREDATARR_TLS` | `auto` | `auto`: https with your certificate files, or a generated one. `off`: plain http, for a listener behind a TLS-terminating proxy. |
| `PREDATARR_TLS_CERT_FILE`, `PREDATARR_TLS_KEY_FILE` | unset | Your PEM certificate chain and private key; set both or neither. A renewed pair is loaded without a restart: predatarr compares the files every minute and reloads on `SIGHUP` (`docker kill -s HUP predatarr`). A pair that does not load is logged and the old one stays. From 14 days before the certificate ends, Status lists a problem and the notification `certificate_expiring` goes out. Unset: a certificate authority and a certificate are generated into `<data dir>/tls/`. |
| `PREDATARR_TLS_HOSTS` | unset | Extra names or addresses (at most 16) for the generated certificate. `localhost`, loopback, the bind address and the public origin's host are always included. |
| `PREDATARR_PLAIN_HTTP` | `proxy` | On the https port, plain http is accepted for the indexer proxy and the *arr webhook only (`proxy`), or not at all (`off`). |
| `PREDATARR_PLAIN_HTTP_NETS` | loopback, `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `fc00::/7` | The peers allowed to use that plain http. |
| `PREDATARR_EXTRA_CA_FILE` | unset | A PEM bundle of extra certificate authorities to trust for outbound https (an *arr behind a private CA). Verification is never turned off. |
| `PREDATARR_LOG` | `info` | Log levels: `error`, `warn`, `info`, `debug`, `trace`, or `target=level` entries separated by commas (`info,predatarr::usenet=debug`). It can be changed while running in Settings, System; a restart returns to this value. |
| `PREDATARR_LOG_FORMAT` | `json` | `json` (one object per line) or `pretty`. |
| `PREDATARR_CONTACT` | unset | An address or URL put into the User-Agent of requests to Wikimedia, whose policy asks for one. At most 128 characters, no parentheses. |
| `PREDATARR_MIGRATION_SNAPSHOTS` | `2` | Copies of the database kept from before an upgrade changes its schema (0 to 20; `0` makes none). See [Upgrading](upgrading.md). |

`PREDATARR_HOST_IP`, `PREDATARR_IMAGE` and `PREDATARR_OFFLINE_PATH` are not read by predatarr. They are the
variables `compose.deploy.yaml` uses: the address to publish the port on (and to name in the generated
certificate), the image to run, and a folder on the host to mount at `/offline` instead of a volume.

## Commands

Run them with `docker compose -f compose.deploy.yaml exec predatarr /predatarr COMMAND`, or
`docker compose -f compose.deploy.yaml run --rm predatarr COMMAND` for the ones that need predatarr stopped.

| Command | What it does |
|---|---|
| `serve` | Run the server (the container's default). One server per data directory: a second is refused. |
| `healthcheck` | Exit 0 when the local server answers `/api/v1/health`. The image uses it as its `HEALTHCHECK`. |
| `gen-key` | Print a new secret key. |
| `gen-cert --out DIR HOST...` | Write a self-signed `cert.pem` and `key.pem` for the given names and addresses. |
| `user list` | List users with their last sign-in and whether two-factor is on. |
| `user add NAME` | Create a user; the password is read from standard input. |
| `user passwd NAME` | Set a password and end the user's sessions. |
| `user rename NAME NEW-NAME` | Rename a user. |
| `user role NAME admin\|viewer` | Make a user an administrator, or a viewer who can only watch the library. Ends their sessions. The last administrator stays one. |
| `user delete NAME` | Delete a user and their sessions (never the last administrator). |
| `user reset-2fa NAME` | Turn two-factor sign-in off for someone who lost their codes. |
| `user remove-passkeys NAME` | Remove every passkey of a user, for a lost or stolen device. The password keeps working. |
| `restore SNAPSHOT` | Put a snapshot in place of the database. predatarr must be stopped. See [Backups](backups.md). |
| `rekey` | Move every stored secret from the previous key to the new one. predatarr must be stopped. |
| `detach INSTANCE [--yes]` | Show what predatarr wrote into that Radarr or Sonarr (indexer entries, webhook, language formats, delay profile, extra-file settings); with `--yes` take it back and pause the instance. predatarr must be stopped. In the GUI: the instance page, Detach. |
| `openapi` | Print the API description. |
| `--version` | Print the version. |

## Ports and paths

- The image listens on `9797`.
- predatarr writes only to `/data`, and to `PREDATARR_OFFLINE_DIR` if you moved it elsewhere: `predatarr.db` (the database), `tls/` (generated
  certificates), `backups/` (scheduled snapshots), `migration-snapshots/` (copies from before
  upgrades), `predatarr.lock` (held while the server runs) and `runs.json` (when the server started
  and how each run ended; Settings → System shows the last one).
- `GET /api/v1/health` answers `ok` to anyone and does nothing else. `GET /api/v1/ready` answers 200
  only when the database answers and every migration is applied (503 otherwise); use it for a load
  balancer or orchestrator.
