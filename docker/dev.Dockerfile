# Toolchain image for building, linting and testing the Rust backend.
# Used through `docker compose run --rm dev <cmd>`; never shipped.
FROM rust:1.95-alpine3.22@sha256:064dfc925d68d1a63f4fd2871bd7dc6e6ea56692989a487185855d62885d90aa

RUN apk add --no-cache musl-dev git \
 && rustup component add rustfmt clippy \
 && cargo install --locked cargo-deny@0.20.2 \
 && rm -rf /usr/local/cargo/registry /usr/local/cargo/git

# Registry cache and build output live in named volumes (see compose.yaml) so
# the dev container can run as any uid without writing build output into the
# source tree. 1777 lets whatever uid the compose file picks own its files.
RUN mkdir -p /cargo /target && chmod 1777 /cargo /target \
 && adduser -D -u 1000 dev
ENV CARGO_HOME=/cargo \
    CARGO_TARGET_DIR=/target \
    PATH=/usr/local/cargo/bin:$PATH
USER 1000:1000
WORKDIR /src
