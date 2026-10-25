#!/bin/sh
# Probes real Radarr/Sonarr for docs/specs/release-filter.md §13 and records the corpus the filter's
# tests compare against (tests/fixtures/filter-corpus.json). Everything runs in containers on an internal
# Docker network; the *arr also get an egress network for TMDB/TVDB lookups (paging probe). Needs: docker.
#
#   sh docs/specs/release-filter-probe/probe.sh | tee docs/specs/release-filter-probe/probe-output.txt
#
# Pass `keep` to leave the stack up.
set -eu
cd "$(dirname "$0")"
out="$(cd ../../../tests/fixtures && pwd)"
c="docker compose"
$c down -v >/dev/null 2>&1 || true
$c up -d --build >/dev/null 2>&1
for s in radarr sonarr; do
  n=0; until [ "$($c ps "$s" --format '{{.Health}}')" = healthy ]; do n=$((n+1)); [ $n -gt 90 ] && { echo "$s did not become healthy"; exit 1; }; sleep 2; done
done
key() { $c exec -T "$1" sh -c "grep -o '<ApiKey>[^<]*' /config/config.xml | cut -c9-"; }
$c exec -T radarr sh -c 'mkdir -p /config/movies && chown 1000:1000 /config/movies'
$c exec -T sonarr sh -c 'mkdir -p /config/tv && chown 1000:1000 /config/tv'
docker run --rm --read-only --cap-drop ALL --security-opt no-new-privileges --user "$(id -u):$(id -g)" \
  --network predatarr-filter-probe_probe -e PYTHONDONTWRITEBYTECODE=1 \
  -e KEY_RADARR="$(key radarr)" -e KEY_SONARR="$(key sonarr)" --tmpfs /tmp \
  -v "$PWD":/probe:ro,Z -v "$out":/out:Z --entrypoint python3 predatarr-probe-mock:local /probe/probe.py
[ "${1:-}" = keep ] || $c down -v >/dev/null 2>&1
