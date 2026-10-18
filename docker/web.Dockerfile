# Toolchain image for building, linting and testing the web GUI.
# Used through `docker compose run --rm web <cmd>`; never shipped.
FROM node:24-alpine3.22@sha256:191c9f0080fcbbc6547a85dc0ff7988072214a355aabdc1d2ec55a7dae5eea8a

# npm cache and node_modules live in named volumes (see compose.yaml); the
# volumes inherit these world-writable, sticky mount points.
RUN mkdir -p /npm-cache /src/web/node_modules \
 && chmod 1777 /npm-cache /src/web/node_modules
ENV npm_config_cache=/npm-cache \
    npm_config_update_notifier=false \
    npm_config_fund=false
USER 1000:1000
WORKDIR /src/web
