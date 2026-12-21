# Toolchain image for building, linting and testing the Rust backend.
# Used through `docker compose run --rm dev <cmd>`; never shipped.
FROM rust:1.99-alpine3.24@sha256:7e9e2d068a107a2adafd19930011178d14a78326053cd4c3a9f7ad3fd049557d

RUN apk add --no-cache musl-dev git nasm \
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
