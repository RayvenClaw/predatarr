# predatarr runtime image (SPEC §10). Every FROM is pinned by tag and digest.
#
#   docker build -t predatarr:local .
#   docker run --rm --network none predatarr:local gen-key > secrets/predatarr_key

FROM node:24-alpine3.22@sha256:191c9f0080fcbbc6547a85dc0ff7988072214a355aabdc1d2ec55a7dae5eea8a AS web
WORKDIR /web
# pnpm comes through corepack at the version and integrity hash pinned in web/package.json
# ("packageManager"); the install fails on any mismatch and on a lockfile that is out of date.
ENV COREPACK_ENABLE_DOWNLOAD_PROMPT=0
RUN corepack enable
COPY web/package.json web/pnpm-lock.yaml web/pnpm-workspace.yaml ./
RUN pnpm install --frozen-lockfile
COPY web/ ./
# Brotli and gzip copies next to each bundle file; the server sends them as they are.
RUN pnpm run build && node scripts/precompress.mjs dist

FROM rust:1.95-alpine3.22@sha256:064dfc925d68d1a63f4fd2871bd7dc6e6ea56692989a487185855d62885d90aa AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY migrations migrations
COPY src src
# musl targets link statically, so the binary runs on distroless/static.
RUN cargo build --release --locked \
 && mkdir /data

FROM gcr.io/distroless/static-debian12:nonroot@sha256:afa5c872c891853ca7fcf1f12c3edb23f7eeef36189728842dd51042ff57f7ab
COPY --from=build /src/target/release/predatarr /predatarr
COPY --from=web /web/dist /web
# An empty /data owned by the runtime user; named volumes inherit it.
COPY --from=build --chown=65532:65532 /data /data
ENV PREDATARR_BIND=0.0.0.0:9797 \
    PREDATARR_DATA_DIR=/data
USER 65532:65532
EXPOSE 9797
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 CMD ["/predatarr", "healthcheck"]
ENTRYPOINT ["/predatarr"]
CMD ["serve"]
