#!/bin/sh
# Probes real Radarr/Sonarr for docs/specs/release-filter.md §13 P12 and P17: does a first release
# replace a file that is a PROPER, does a PROPER replace a file that meets the cutoff, and what does
# "Propers and Repacks" change? A library with one PROPER and one first-release file each (media.sh), a
# Newznab mock with first releases, PROPERs and REPACKs (mock.mjs), and the *arr's own interactive search read back with its rejections (probe.mjs). Everything runs in
# containers; the *arr also get an egress network for the TMDB/TVDB lookup of the two titles.
# Needs: docker, and the web dev image for node (`docker compose build web`).
#
#   sh docs/specs/release-filter-probe/revision/probe.sh | tee docs/specs/release-filter-probe/revision/probe-output.txt
#
# Pass `keep` to leave the stack up.
set -eu
cd "$(dirname "$0")"
c="docker compose"
$c down -v >/dev/null 2>&1 || true
$c up -d --build >/dev/null 2>&1
for s in radarr sonarr; do
  n=0; until [ "$($c ps "$s" --format '{{.Health}}')" = healthy ]; do n=$((n+1)); [ $n -gt 90 ] && { echo "$s did not become healthy"; exit 1; }; sleep 2; done
done
key() { $c exec -T "$1" sh -c "grep -o '<ApiKey>[^<]*' /config/config.xml | cut -c9-"; }
docker run --rm --read-only --cap-drop ALL --security-opt no-new-privileges \
  --network predatarr-revision-probe_probe \
  -e KEY_RADARR="$(key radarr)" -e KEY_SONARR="$(key sonarr)" \
  -v "$PWD":/probe:ro,Z --entrypoint node predatarr-web-dev:local /probe/probe.mjs
[ "${1:-}" = keep ] || $c down -v >/dev/null 2>&1
