# Toolchain image for building, linting and testing the web GUI.
# Used through `docker compose run --rm web <cmd>`; never shipped.
FROM node:26-alpine3.24@sha256:c6ad9e9c1d80f6eb607c26b4b0a132ff7a2344fad1c78ea3baa2a7d4c8de6d94

# pnpm comes through corepack at the version and integrity hash pinned in web/package.json
# ("packageManager"), installed once here so a run needs no download.
ENV COREPACK_HOME=/opt/corepack \
    COREPACK_ENABLE_DOWNLOAD_PROMPT=0
COPY web/package.json /tmp/pnpm-pin/package.json
# Node 26 no longer ships corepack, so it comes as a tarball checked against its published hash.
WORKDIR /tmp/corepack
RUN npm pack --silent corepack@0.36.0 \
 && echo "4a2889b01859a9d0623c74c497a393dec012ad1aca21c61340cb15197c7a104fe033c5853306237885fc4edf11894e08bf627a2db4fc2a919f08eb01a51581ff  corepack-0.36.0.tgz" | sha512sum -c - \
 && npm install --global --ignore-scripts ./corepack-0.36.0.tgz \
 && rm corepack-0.36.0.tgz \
 && corepack enable \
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
