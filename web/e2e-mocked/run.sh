#!/bin/sh
# Mocked-API GUI audits in the pinned Playwright image. From the repo root:
#   docker run --rm -u 0:0 -v web-node-modules:/src/web/node_modules ... (see below)
# usage: sh web/e2e-mocked/run.sh <dist dir> <node_modules volume> [playwright args]
# Build dist first: pnpm exec vite build --outDir <dist> in the web container.
set -eu
DIST=$(cd "$1" && pwd); NM=$2; shift 2
SHOTS=${SHOTS:-/tmp/gui-audit-shots}; mkdir -p "$SHOTS"
exec docker run --rm --cap-drop ALL --security-opt no-new-privileges --ipc host --network none \
  -u 0:0 -e HOME=/tmp -e DIST=/dist -e SHOTS=/shots \
  -v "$PWD":/src:ro,Z -v "$DIST":/dist:ro,Z -v "$NM":/src/web/node_modules:ro -v "$SHOTS":/shots:Z \
  -w /src/web mcr.microsoft.com/playwright:v1.64.1-noble@sha256:7852dc5a7d72f5fe458a597d690f6c42fbc8e9e26ddfa95f8e6ef552558d9bbf \
  node node_modules/@playwright/test/cli.js test -c e2e-mocked/playwright.config.ts "$@"
