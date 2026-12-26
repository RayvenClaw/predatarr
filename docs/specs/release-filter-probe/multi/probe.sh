#!/bin/sh
# Asks Radarr and Sonarr which languages they give a MULTi release whose feed names some with `language`
# attributes, for docs/specs/indexer-proxy.md §5.13 (P21 of release-filter.md §13). Everything runs in
# containers on an internal Docker network; the library is written into the databases. Needs: docker.
#
#   sh docs/specs/release-filter-probe/multi/probe.sh | tee docs/specs/release-filter-probe/multi/probe-output.txt
#
# The versions are the oldest, one in the middle and the newest of ../versions/probe.sh.
set -eu
cd "$(dirname "$0")"
key=0123456789abcdef0123456789abcdef
net=predatarr-multi-probe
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
  case "$app:$version" in
    radarr:5.0.3.8127 | radarr:6.4.4.10685 | radarr:7.1.2.11103 | sonarr:4.0.0.741 | sonarr:4.0.15.2941 | sonarr:4.0.20.3014) ;;
    *) continue ;;
  esac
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
  --network-alias probe -e PYTHONDONTWRITEBYTECODE=1 -e "KEY=$key" -v "$PWD":/probe:ro,Z $mounts \
  --name "$net-probe" python:3.14-alpine@sha256:9d944bbbe74e157fd2489f44c5217fdf29c5edde90a11f1a99626570ae0ce193 \
  python3 /probe/probe.py $list
