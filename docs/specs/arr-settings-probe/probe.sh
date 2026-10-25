#!/bin/sh
# Probes real Radarr 6.4.4 and Sonarr 4.0.20 for the *arr settings specs (docs/specs/arr-webhook.md,
# arr-language-formats.md, arr-extra-files.md, arr-delay-profiles.md, arr-health.md). Everything runs in
# containers; the *arr get an egress network for TMDB/TVDB lookups, the mock receiver does not. Needs: docker.
#
#   sh docs/specs/arr-settings-probe/probe.sh | tee docs/specs/arr-settings-probe/probe-output.txt
#
# Pass `keep` to leave the stack up. Output: FINDING blocks; the specs quote them.
set -eu
cd "$(dirname "$0")"
c="docker compose"
$c down -v >/dev/null 2>&1 || true
$c up -d --build >/dev/null 2>&1
for s in radarr sonarr; do
  n=0; until [ "$($c ps "$s" --format '{{.Health}}')" = healthy ]; do n=$((n+1)); [ $n -gt 90 ] && { echo "$s did not become healthy"; exit 1; }; sleep 2; done
done
key() { $c exec -T "$1" sh -c "grep -o '<ApiKey>[^<]*' /config/config.xml | cut -c9-"; }
$c exec -T radarr sh -c "mkdir -p /media/blackhole/radarr/nzb /media/blackhole/radarr/watch /media/blackhole/sonarr/nzb /media/blackhole/sonarr/watch && chown -R 1000:1000 /media/blackhole"
docker run --rm --read-only --cap-drop ALL --security-opt no-new-privileges --user 1000:1000 --network predatarr-arrprobe_probe \
  -e PYTHONDONTWRITEBYTECODE=1 -e KEY_RADARR="$(key radarr)" -e KEY_SONARR="$(key sonarr)" \
  --tmpfs /tmp -v "$PWD/probe.py":/probe.py:ro,Z -v predatarr-arrprobe_cfg-radarr:/cfg/radarr:ro \
  -v predatarr-arrprobe_cfg-sonarr:/cfg/sonarr:ro -v predatarr-arrprobe_media:/media \
  --entrypoint python3 predatarr-arrprobe-hook:local /probe.py "$@"
[ "${1:-}" = keep ] || $c down -v >/dev/null 2>&1
