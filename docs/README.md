# predatarr documentation

For people who run predatarr. The design notes and per-feature specifications are in
[SPEC.md](SPEC.md) and [specs/](specs/).

| Page | What it covers |
|---|---|
| [Quickstart](quickstart.md) | Run it with Docker Compose, sign in, connect Sonarr and Radarr |
| [Configuration](configuration.md) | Every environment variable and command |
| [Upgrading and rolling back](upgrading.md) | What happens at an upgrade, and how to go back |
| [Reverse proxy and forward auth](reverse-proxy.md) | nginx, Caddy, Traefik, Authelia, Authentik |
| [Backups](backups.md) | Scheduled snapshots, downloads, restore, key rotation |
| [Troubleshooting](troubleshooting.md) | Health checks, the status page, logs, common failures |

The API is described by the OpenAPI document and a readable reference, both under
Settings, Users and keys once you are signed in.
