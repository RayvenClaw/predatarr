# Toolchain image for building, linting and testing the web GUI.
# Used through `docker compose run --rm web <cmd>`; never shipped.
FROM node:24-alpine3.22@sha256:191c9f0080fcbbc6547a85dc0ff7988072214a355aabdc1d2ec55a7dae5eea8a

# pnpm comes through corepack at the version and integrity hash pinned in web/package.json
# ("packageManager"), installed once here so a run needs no download.
ENV COREPACK_HOME=/opt/corepack \
    COREPACK_ENABLE_DOWNLOAD_PROMPT=0
COPY web/package.json /tmp/pnpm-pin/package.json
RUN corepack enable \
 && cd /tmp/pnpm-pin && corepack install \
 # pnpm fetches its native binary on first use: do it here, as root, not on every run.
 && pnpm --version \
 && rm -rf /tmp/pnpm-pin \
 && chmod -R a+rX /opt/corepack

# The pnpm store and node_modules live in named volumes (see compose.yaml); the volumes
# inherit these world-writable, sticky mount points.
RUN mkdir -p /pnpm-store /src/web/node_modules \
 && chmod 1777 /pnpm-store /src/web/node_modules
ENV npm_config_store_dir=/pnpm-store \
    npm_config_update_notifier=false \
    npm_config_fund=false
USER 1000:1000
WORKDIR /src/web
