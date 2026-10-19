#!/bin/sh
# Probes real Radarr/Sonarr/Prowlarr for docs/specs/indexer-proxy.md §12. Everything runs in containers on an
# internal Docker network (the *arr also get an egress network for TMDB/TVDB metadata lookups). Needs: docker.
#
#   sh docs/specs/indexer-proxy-probe/probe.sh | tee probe-output.txt
#
# Pass `keep` to leave the stack up. Output: FINDING blocks; copy the answers into the spec.
set -eu
cd "$(dirname "$0")"
c="docker compose"
$c down -v >/dev/null 2>&1 || true
$c up -d --build >/dev/null 2>&1
for s in radarr sonarr prowlarr; do
  n=0; until [ "$($c ps "$s" --format '{{.Health}}')" = healthy ]; do n=$((n+1)); [ $n -gt 90 ] && { echo "$s did not become healthy"; exit 1; }; sleep 2; done
done
key() { $c exec -T "$1" sh -c "grep -o '<ApiKey>[^<]*' /config/config.xml | cut -c9-"; }
$c exec -T radarr sh -c 'mkdir -p /config/movies && chown 1000:1000 /config/movies'
$c exec -T sonarr sh -c 'mkdir -p /config/tv && chown 1000:1000 /config/tv'
run() { # run probe.py inside the mock image, read-only, as root only to read the *arr config volumes
  docker run --rm --read-only --cap-drop ALL --security-opt no-new-privileges --user 0 --network predatarr-probe_probe \
    -e PYTHONDONTWRITEBYTECODE=1 -e KEY_RADARR="$(key radarr)" -e KEY_SONARR="$(key sonarr)" -e KEY_PROWLARR="$(key prowlarr)" \
    --tmpfs /tmp -v "$PWD/probe.py":/probe.py:ro,Z -v predatarr-probe_cfg-radarr:/cfg/radarr:ro -v predatarr-probe_cfg-sonarr:/cfg/sonarr:ro \
    --entrypoint python3 predatarr-probe-mock:local /probe.py "$@"
}
run
# D2: the mock makes a new CA on every start; fetch it, then trust it in Radarr's OS store, then test https.
$c exec -T mock cat /tmp/tls/ca.pem > .probe-ca.pem
$c -f compose.yaml -f compose.ca.yaml up -d --force-recreate radarr >/dev/null 2>&1
n=0; until [ "$($c ps radarr --format '{{.Health}}')" = healthy ]; do n=$((n+1)); [ $n -gt 90 ] && exit 1; sleep 2; done
run ca
rm -f .probe-ca.pem
[ "${1:-}" = keep ] || $c down -v >/dev/null 2>&1
