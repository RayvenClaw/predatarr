#!/bin/sh
# Asks the oldest and the newest supported Radarr and Sonarr what `POST /api/v3/release` answers and leaves
# in the history, for docs/SPEC.md §6.4. Everything runs in containers on an internal Docker network.
# Needs: docker.
#
#   sh docs/specs/release-check-probe/probe.sh | tee docs/specs/release-check-probe/probe-output.txt
set -eu
cd "$(dirname "$0")"
key=0123456789abcdef0123456789abcdef
net=predatarr-release-check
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
  docker volume create --label "$net" "$net-$app-$version" >/dev/null
  docker run -d --label "$net" --network "$net" --name "$net-$app-$version" --network-alias "$app-$version" --memory 700m \
    -e PUID=1000 -e PGID=1000 -v "$net-$app-$version:/config" --entrypoint sh "linuxserver/$app@$digest" -c \
    "mkdir -p /config/nzb /config/done && echo '<Config><ApiKey>$key</ApiKey><LogLevel>error</LogLevel><AnalyticsEnabled>False</AnalyticsEnabled></Config>' > /config/config.xml && chown -R 1000:1000 /config && exec /init" >/dev/null
  list="$list $app:$version"
  mounts="$mounts -v $net-$app-$version:/work/$app-$version"
done <<EOT
radarr 5.0.3.8127 sha256:9d963b1a7cf228904a0d17ad99e5fe2aeb91c17432dbe166ba1950664e3a9f86
radarr 7.1.2.11103 sha256:70ac2568d013c5dbdd19c4d44096aa21bf6bd4f72df1c0acbb5a032074b3ca3d
sonarr 4.0.0.741 sha256:b1eeafb10a3eaa151694e3dd893c136d745c5d61ebbe9c731e65ca336a39a117
sonarr 4.0.20.3014 sha256:44b06045a98bc1f237b9ffefc4b28dab64cb29305e4a2a94875ae93b5224e4cc
EOT
docker run --rm --label "$net" --read-only --cap-drop ALL --security-opt no-new-privileges --user 1000:1000 --network "$net" \
  --network-alias probe -e PYTHONDONTWRITEBYTECODE=1 -e PYTHONUNBUFFERED=1 -e "KEY=$key" -v "$PWD":/probe:ro,Z \
  -v "$PWD/../release-filter-probe/limits":/limits:ro,Z $mounts --name "$net-probe" \
  python:3.14-alpine@sha256:9d944bbbe74e157fd2489f44c5217fdf29c5edde90a11f1a99626570ae0ce193 python3 /probe/probe.py $list
