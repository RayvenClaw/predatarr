#!/bin/sh
# The Rust gate every commit must pass. Runs inside the dev container:
#   docker compose run --rm dev sh docker/check-rust.sh
set -eu
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo deny --log-level error check
cargo test --locked -q
echo "rust gate: OK"
