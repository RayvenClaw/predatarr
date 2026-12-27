A reverse proxy is optional. Use one for a public certificate, or for one login in front of several tools.

## What to set

| Setting | Why |
|---|---|
| `PREDATARR_PUBLIC_ORIGIN=https://predatarr.example.org` | The address people type. Without it, a proxy that changes `Host` breaks every sign-in with a 403. |
| `PREDATARR_TRUSTED_PROXIES=172.18.0.0/16` | Your proxy's address or network, so predatarr sees who is really calling. Otherwise everyone shares one sign-in lockout. |
| `PREDATARR_TLS=off` | Optional: plain http between proxy and predatarr, on a network only the proxy can reach. The browser must still use https. |
| `PREDATARR_BASE_PATH=/predatarr` | Only when serving under a path. The proxy must not strip it. |

In the proxy itself:

- Pass `Host` and `X-Forwarded-For`.
- Turn response buffering off and allow long timeouts, for live updates and video.

## A minimal nginx example

```nginx
server {
    listen 443 ssl;
    server_name predatarr.example.org;
    # ssl_certificate / ssl_certificate_key ...

    location / {
        proxy_pass https://predatarr:9797;      # or http:// with PREDATARR_TLS=off
        proxy_ssl_verify off;                   # private hop to predatarr's own certificate
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_http_version 1.1;
        proxy_buffering off;
        proxy_read_timeout 1h;
    }
}
```

Examples for **Caddy** and **Traefik**, and all of them with **Authelia** or **Authentik**, are in the [reverse proxy documentation](https://github.com/RayvenClaw/predatarr/blob/main/docs/reverse-proxy.md).

## Signing in through the proxy

With `PREDATARR_AUTH_MODE=proxy`, predatarr has no login of its own. The proxy signs people in and sends their name in the `Remote-User` header, or the one named by `PREDATARR_PROXY_USER_HEADER`.

> [!WARNING]
> The proxy must **replace** that header on every request and never pass on one the client sent. Everyone it lets in is an administrator, unless that name is a [viewer](https://github.com/RayvenClaw/predatarr/wiki/Users-and-sign-in#users-and-viewers) in predatarr.

These paths must stay reachable without the proxy's login, because Radarr, Sonarr and other devices call them with keys of their own:

| Path | Used by |
|---|---|
| `/torznab/` | Radarr and Sonarr, for searches and downloads |
| `/hooks/` | their webhook |
| `/cast/` | playing on another screen |
| `/api/v1/health`, `/api/v1/ready` | health checks |

It is simpler still to give Radarr and Sonarr predatarr's direct address, such as `http://predatarr:9797` on a shared Docker network.
