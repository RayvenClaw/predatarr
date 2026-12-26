#!/bin/sh
# Probes a real Sonarr for docs/specs/release-filter.md §13 P17: which season and episode does it ask
# an indexer for when a series has scene numbering, or an alternate title with a season of its own?
# The library is written into Sonarr's database while it is stopped (seed.py), as the numbering comes
# from services that change; the searches and the answers are Sonarr's own (probe.py). Needs: docker.
#
#   sh docs/specs/release-filter-probe/scene/probe.sh | tee docs/specs/release-filter-probe/scene/probe-output.txt
#
# Pass `keep` to leave the stack up.
set -eu
cd "$(dirname "$0")"
c="docker compose"
healthy() {
  n=0; until [ "$($c ps sonarr --format '{{.Health}}')" = healthy ]; do n=$((n+1)); [ $n -gt 90 ] && { echo "sonarr did not become healthy"; exit 1; }; sleep 2; done
}
py="docker run --rm --read-only --cap-drop ALL --security-opt no-new-privileges -v $PWD:/probe:ro,Z"
$c down -v >/dev/null 2>&1 || true
$c up -d --build >/dev/null 2>&1
healthy
key="$($c exec -T sonarr sh -c "grep -o '<ApiKey>[^<]*' /config/config.xml | cut -c9-")"
$c exec -T sonarr sh -c 'mkdir -p /config/tv && chown 1000:1000 /config/tv'
$c stop sonarr >/dev/null 2>&1
$py --network none --user 1000:1000 -v predatarr-scene-probe_cfg-sonarr:/config \
  --entrypoint python3 predatarr-probe-mock:local /probe/seed.py
$c start sonarr >/dev/null 2>&1
healthy
$py --network predatarr-scene-probe_probe -e KEY_SONARR="$key" -e PYTHONDONTWRITEBYTECODE=1 \
  --entrypoint python3 predatarr-probe-mock:local /probe/probe.py
[ "${1:-}" = keep ] || $c down -v >/dev/null 2>&1
