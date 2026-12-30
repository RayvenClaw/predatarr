# predatarr runtime image (SPEC §10). Every FROM that names an image is pinned by tag and digest.
#
#   docker build -t predatarr:local .
#   docker run --rm --network none predatarr:local gen-key > secrets/predatarr_key

FROM node:26-alpine3.24@sha256:dd6f241b9c59c6b93629e3b597f4581a834bce342b9834a68cd6cb264abe113f AS web
WORKDIR /web
# pnpm comes through corepack at the version and integrity hash pinned in web/package.json
# ("packageManager"); the install fails on any mismatch and on a lockfile that is out of date.
ENV COREPACK_ENABLE_DOWNLOAD_PROMPT=0
# Node 26 no longer ships corepack, so it comes as a tarball checked against its published hash.
WORKDIR /tmp/corepack
RUN npm pack --silent corepack@0.36.0 \
 && echo "4a2889b01859a9d0623c74c497a393dec012ad1aca21c61340cb15197c7a104fe033c5853306237885fc4edf11894e08bf627a2db4fc2a919f08eb01a51581ff  corepack-0.36.0.tgz" | sha512sum -c - \
 && npm install --global --ignore-scripts ./corepack-0.36.0.tgz \
 && rm corepack-0.36.0.tgz \
 && corepack enable
WORKDIR /web
COPY web/package.json web/pnpm-lock.yaml web/pnpm-workspace.yaml ./
RUN pnpm install --frozen-lockfile
COPY web/ ./
# Brotli and gzip copies next to each bundle file; the server sends them as they are.
# licenses.txt: the license texts of what the bundle contains, linked from Settings.
COPY LICENSE /LICENSE
RUN pnpm run build && node scripts/licenses.mjs /LICENSE dist/licenses.txt && node scripts/precompress.mjs dist

FROM rust:1.99-alpine3.24@sha256:44819b27be4c97b0e4d7203bd2e02c4820f97700211b6a37fb4c246a2de59383 AS build
# nasm: the assembly of rav1e, the AVIF encoder of the release pictures.
RUN apk add --no-cache musl-dev nasm
WORKDIR /src
COPY .cargo .cargo
COPY Cargo.toml Cargo.lock ./
COPY migrations migrations
COPY src src
# Built into the binary for "What's new" (src/updates.rs).
COPY CHANGELOG.md ./
COPY docker/licenses.sh docker/licenses.sh
COPY docker/licenses docker/licenses
# What this build is, shown in the status page and by `--version` (src/version.rs reads them at compile time).
ARG VERSION=
ARG COMMIT=
# musl targets link statically, so the binary needs nothing from the image it runs in.
# The registry, git checkouts and build output are BuildKit cache mounts: an edit to src/ recompiles
# predatarr only, not the crates it depends on, as long as the builder keeps its cache. The binary is
# copied out of the cache mount in the same step, since the mount is not part of the layer.
# `touch`: cargo compares file times, and a source older than the last build in the mount (another
# tag, another branch) would pass for built. Past 6 GB of old crate versions the output starts over.
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    if [ "$(du -sm target | cut -f1)" -gt 6144 ]; then find target -mindepth 1 -delete; fi \
 && find src migrations CHANGELOG.md -type f -exec touch {} + \
 && PREDATARR_VERSION="$VERSION" PREDATARR_COMMIT="$COMMIT" cargo build --release --locked \
 && install -D target/release/predatarr /out/predatarr \
 && sh docker/licenses.sh > /out/third-party.txt \
 && mkdir /data
# A child of what is copied, because COPY gives the directory it is told to create default modes.
RUN mkdir -p -m 755 /image && mkdir -m 1777 /image/tmp

# Nothing but predatarr: TLS roots and time zone rules are built into the binary and the user is a
# number, so no CA bundle, time zones or passwd file are needed. Docker adds /dev and the resolver
# files itself.
FROM scratch
ARG VERSION=
ARG COMMIT=
LABEL org.opencontainers.image.title="predatarr" \
      org.opencontainers.image.licenses="GPL-3.0-only" \
      org.opencontainers.image.version="$VERSION" \
      org.opencontainers.image.revision="$COMMIT"
COPY --from=build /out/predatarr /predatarr
COPY --from=web /web/dist /web
COPY LICENSE THIRD-PARTY.md /licenses/
COPY --from=build /out/third-party.txt /licenses/third-party.txt
# An empty /data owned by the runtime user; named volumes inherit it.
COPY --from=build --chown=65532:65532 /data /data
# For a mount of its own for offline copies (PREDATARR_OFFLINE_DIR=/offline): a named volume inherits
# the owner.
COPY --from=build --chown=65532:65532 /data /offline
# Writable when the container is not read-only, as it was on the image before this one.
COPY --from=build /image /
ENV PREDATARR_BIND=0.0.0.0:9797 \
    PREDATARR_DATA_DIR=/data
USER 65532:65532
EXPOSE 9797
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 CMD ["/predatarr", "healthcheck"]
ENTRYPOINT ["/predatarr"]
CMD ["serve"]
