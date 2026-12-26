#!/bin/sh
# Asks every supported generation of Radarr and Sonarr which releases it refuses for their size and for
# its release profiles, for docs/specs/release-filter.md §13 P17 and P18, and records the answers the
# filter's tests compare against (tests/fixtures/filter-limits.json). Everything runs in containers on an
# internal Docker network; nothing is asked of the internet, the library is written into the databases.
# Needs: docker, about 6 GB of memory.
#
#   sh docs/specs/release-filter-probe/limits/probe.sh | tee docs/specs/release-filter-probe/limits/probe-output.txt
#
# The versions are those of ../versions/probe.sh. Name some (`radarr:7.0.3.10918`) to ask only those and
# leave the recording alone.
set -eu
cd "$(dirname "$0")"
key=0123456789abcdef0123456789abcdef
net=predatarr-filter-limits
only=" $* "
if [ $# = 0 ]; then out="$(cd ../../../../tests/fixtures && pwd)"; else out="$(mktemp -d)"; fi
down() {
  docker ps -aq --filter "label=$net" | xargs -r docker rm -fv >/dev/null
  docker volume ls -q --filter "label=$net" | xargs -r docker volume rm >/dev/null
  docker network rm "$net" >/dev/null 2>&1 || true
}
trap down EXIT
down
docker network create --internal "$net" >/dev/null
list=
mounts=
while read -r app version digest; do
  case $app in radarr | sonarr) ;; *) continue ;; esac
  [ $# = 0 ] || case $only in *" $app:$version "*) ;; *) continue ;; esac
  docker volume create --label "$net" "$net-$app-$version" >/dev/null
  # Radarr 5 reads its key from the file alone.
  docker run -d --label "$net" --network "$net" --name "$net-$app-$version" --network-alias "$app-$version" --memory 700m \
    -e PUID=1000 -e PGID=1000 -v "$net-$app-$version:/config" --entrypoint sh "linuxserver/$app@$digest" -c \
    "echo '<Config><ApiKey>$key</ApiKey><LogLevel>error</LogLevel><AnalyticsEnabled>False</AnalyticsEnabled></Config>' > /config/config.xml && chown -R 1000:1000 /config && exec /init" >/dev/null
  list="$list $app:$version"
  mounts="$mounts -v $net-$app-$version:/work/$app-$version"
done <../versions/probe.sh
# As the user the *arr run as, who owns their databases.
docker run --rm --label "$net" --read-only --cap-drop ALL --security-opt no-new-privileges --user 1000:1000 --network "$net" \
  --network-alias probe -e PYTHONDONTWRITEBYTECODE=1 -e "KEY=$key" -v "$PWD":/probe:ro,Z $mounts --tmpfs /out:mode=1777 \
  --name "$net-probe" python:3.14-alpine@sha256:9d944bbbe74e157fd2489f44c5217fdf29c5edde90a11f1a99626570ae0ce193 \
  sh -c 'python3 /probe/record.py "$@" && echo ---- && cat /out/filter-limits.json' - $list >"$out/.limits"
sed '/^----$/,$d' "$out/.limits"
sed '1,/^----$/d' "$out/.limits" >"$out/filter-limits.json"
rm "$out/.limits"
