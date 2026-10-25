#!/bin/sh
# The Rust gate every commit must pass. Runs inside the dev container:
#   docker compose run --rm dev sh docker/check-rust.sh
#
# CI runs the two halves as separate steps so a format or licence/advisory
# failure shows up in seconds, before the long compile:
#   sh docker/check-rust.sh lint    # fmt, deny: no build needed
#   sh docker/check-rust.sh build   # clippy, tests
set -eu
stage=${1:-all}
case $stage in
all | lint | build) ;;
*)
	echo "usage: check-rust.sh [all|lint|build]" >&2
	exit 2
	;;
esac

if [ "$stage" != build ]; then
	cargo fmt --check
	cargo deny --log-level error check
fi
if [ "$stage" != lint ]; then
	cargo clippy --all-targets --locked -- -D warnings
	cargo test --locked -q
fi
if [ "$stage" = all ]; then echo "rust gate: OK"; else echo "rust gate ($stage): OK"; fi
