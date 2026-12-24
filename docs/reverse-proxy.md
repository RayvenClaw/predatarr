# Reverse proxy and forward auth

predatarr serves https itself (a generated certificate, or yours), so a reverse proxy is optional. Use
one when you want a name and a certificate from a public authority, one login in front of several
tools, or one address for everything.

## What predatarr needs from a proxy

1. **TLS between proxy and predatarr, or none.** Either leave predatarr on https and proxy to
   `https://predatarr:9797` (the proxy must then trust predatarr's certificate, or skip verification
   on that private hop), or set `PREDATARR_TLS=off` and proxy to `http://predatarr:9797` on a network
   only the proxy can reach. The login cookie is `Secure`, so the browser must reach the proxy over
   https either way.
2. **`PREDATARR_PUBLIC_ORIGIN=https://predatarr.example.org`**, the address users type. A browser
   request that changes something is refused (403) unless its `Origin` header equals this origin or the
   request's own `Host`; a proxy that rewrites `Host` breaks every sign-in without it. The log says what
   was compared.
3. **`PREDATARR_TRUSTED_PROXIES=<proxy address or network>`.** From these peers predatarr reads the
   client address out of `X-Forwarded-For` (the nearest entry that is not itself a listed proxy), for the
   login throttle and the audit log. Without it every user looks like the proxy and shares one lockout.
4. **Pass `Host` and `X-Forwarded-For`**, and turn response buffering off for the event stream
   (`/api/v1/events`) and the watch page's video, which are long responses. Give them long timeouts.
5. **Let the *arr's own calls through without a login page.** Radarr and Sonarr call predatarr's indexer
   proxy and webhook themselves, with their own keys. These paths must not sit behind forward auth:
   `/torznab/` (the indexer proxy, and the download links under it), `/hooks/<id>` (the webhook) and,
   for cast links, `/cast/`. Also leave `/api/v1/health` and `/api/v1/ready` open for health checks.
   Scripts that use an API key (`X-Api-Key`) need `/api/` to bypass the login too, or the proxy must
   let that header through.

If the *arr can reach predatarr directly (same Docker network), point it there instead of through the
proxy. The indexer proxy and webhook also accept plain http from private networks on predatarr's own
port (`PREDATARR_PLAIN_HTTP`).

## Forward auth

With `PREDATARR_AUTH_MODE=proxy`, predatarr has no login of its own: the proxy authenticates the
user and sends the name in a header.

- The header is `Remote-User` unless `PREDATARR_PROXY_USER_HEADER` names another.
- It is believed only from a peer in `PREDATARR_TRUSTED_PROXIES` (required in this mode). The same
  header from any other address gets 401 and an audit entry.
- The value is 1 to 256 characters from letters, digits and `. _ - @ +`; anything else is refused.
- The proxy must **replace** the header on every request, never pass on one the client sent. Every
  configuration below does.
- A request carrying `X-Api-Key` is checked as an API key first, so scripts keep working beside it.
- Everyone the proxy lets in is an administrator, except a name that is a viewer in predatarr. To let
  somebody only watch, create that name with `predatarr user add NAME` and `predatarr user role NAME
  viewer`. Restrict who gets in at the proxy (the identity provider's access rules).
- There are no passwords, sessions or two-factor settings in this mode, and no user list: the
  Users, Password, Sessions and Two-factor sections of Settings do not apply.

## nginx

Local login (no forward auth):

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

With Authelia (`auth_request`), and the *arr paths open:

```nginx
location = /internal/authelia {
    internal;
    proxy_pass http://authelia:9091/api/authz/auth-request;
    proxy_set_header X-Original-URL $scheme://$http_host$request_uri;
    proxy_set_header X-Forwarded-Method $request_method;
    proxy_set_header Content-Length "";
    proxy_pass_request_body off;
}

location ~ ^/(torznab/|hooks/|cast/|api/v1/(health|ready)$) {
    proxy_pass https://predatarr:9797;
    proxy_ssl_verify off;
    proxy_set_header Host $host;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header Remote-User "";
}

location / {
    auth_request /internal/authelia;
    auth_request_set $user $upstream_http_remote_user;
    error_page 401 =302 https://auth.example.org/?rd=$scheme://$http_host$request_uri;

    proxy_pass https://predatarr:9797;
    proxy_ssl_verify off;
    proxy_set_header Host $host;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header Remote-User $user;     # replaces anything the client sent
    proxy_buffering off;
    proxy_read_timeout 1h;
}
```

## Caddy

```caddy
predatarr.example.org {
    # Local login:
    reverse_proxy https://predatarr:9797 {
        transport http {
            tls_insecure_skip_verify
        }
        flush_interval -1
    }
}
```

With Authelia forward auth (Caddy 2.5 or newer):

```caddy
predatarr.example.org {
    @arr path /torznab/* /hooks/* /cast/* /api/v1/health /api/v1/ready
    handle @arr {
        reverse_proxy https://predatarr:9797 {
            transport http {
                tls_insecure_skip_verify
            }
            header_up -Remote-User
        }
    }
    handle {
        forward_auth authelia:9091 {
            uri /api/authz/forward-auth
            copy_headers Remote-User
        }
        reverse_proxy https://predatarr:9797 {
            transport http {
                tls_insecure_skip_verify
            }
            flush_interval -1
        }
    }
}
```

Test it: send your own `Remote-User` header with curl on a request the proxy rejects or lets through, and check that predatarr never sees your value. Caddy replaces the header with the one Authelia returned; if a version of your proxy does not, add `header_up -Remote-User` before the forward auth step.

## Traefik (Docker labels)

```yaml
services:
  predatarr:
    image: ${PREDATARR_IMAGE}
    environment:
      PREDATARR_TLS: "off"
      PREDATARR_PUBLIC_ORIGIN: https://predatarr.example.org
      PREDATARR_TRUSTED_PROXIES: 172.18.0.0/16      # the network Traefik is on
      PREDATARR_AUTH_MODE: proxy                     # only with forward auth
    labels:
      traefik.enable: "true"
      traefik.http.routers.predatarr.rule: Host(`predatarr.example.org`)
      traefik.http.routers.predatarr.entrypoints: websecure
      traefik.http.routers.predatarr.tls: "true"
      traefik.http.routers.predatarr.middlewares: authelia@docker
      traefik.http.services.predatarr.loadbalancer.server.port: "9797"
      # The *arr's own calls: a router that wins by priority and has no middleware.
      traefik.http.routers.predatarr-arr.rule: >-
        Host(`predatarr.example.org`) && (PathPrefix(`/torznab/`) || PathPrefix(`/hooks/`) ||
        PathPrefix(`/cast/`) || Path(`/api/v1/health`) || Path(`/api/v1/ready`))
      traefik.http.routers.predatarr-arr.priority: "100"
      traefik.http.routers.predatarr-arr.entrypoints: websecure
      traefik.http.routers.predatarr-arr.tls: "true"
      traefik.http.routers.predatarr-arr.service: predatarr
```

On the Authelia side the middleware is a `forwardAuth`:

```yaml
traefik.http.middlewares.authelia.forwardauth.address: http://authelia:9091/api/authz/forward-auth
traefik.http.middlewares.authelia.forwardauth.trustForwardHeader: "true"
traefik.http.middlewares.authelia.forwardauth.authResponseHeaders: Remote-User
```

Traefik copies only the listed response headers onto the request, replacing a client's own.

## Authelia and Authentik in short

- **Authelia** answers with `Remote-User`, which is predatarr's default header. Nothing to set on the
  predatarr side beyond `PREDATARR_AUTH_MODE=proxy` and `PREDATARR_TRUSTED_PROXIES`.
- **Authentik** (proxy outpost) answers with `X-authentik-username`. Set
  `PREDATARR_PROXY_USER_HEADER=X-authentik-username` and forward that header (Traefik:
  `authResponseHeaders: X-authentik-username`; Caddy: `copy_headers X-Authentik-Username`; nginx:
  `auth_request_set $user $upstream_http_x_authentik_username;` and
  `proxy_set_header X-authentik-username $user;`). Authentik's outpost address replaces
  `authelia:9091/api/authz/forward-auth` in the examples above: for the embedded outpost that is
  `/outpost.goauthentik.io/auth/nginx`, `/outpost.goauthentik.io/auth/caddy` or
  `/outpost.goauthentik.io/auth/traefik` on the Authentik host.

## Under a path

To serve predatarr at `https://example.org/predatarr/`, set `PREDATARR_BASE_PATH=/predatarr` and
proxy `/predatarr/` to predatarr **without** stripping the prefix. Set `PREDATARR_PUBLIC_ORIGIN` to the
origin alone (`https://example.org`).
