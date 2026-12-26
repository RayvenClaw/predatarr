#!/bin/sh
# Asks every supported generation of Radarr and Sonarr what it reads in the titles of titles.json, for
# docs/specs/release-filter.md §13 P16, and records the answers the filter's tests compare against
# (tests/fixtures/filter-versions.json). Everything runs in containers on an internal Docker network.
# Needs: docker, about 4 GB of memory.
#
#   sh docs/specs/release-filter-probe/versions/probe.sh | tee docs/specs/release-filter-probe/versions/probe-output.txt
#
# A new version: add its image below. The parsers changed between the ones listed (spec §5.1); add
# titles to titles.json when a new one changes something else.
set -eu
cd "$(dirname "$0")"
out="$(cd ../../../../tests/fixtures && pwd)"
key=0123456789abcdef0123456789abcdef
images="
radarr 5.0.3.8127 sha256:9d963b1a7cf228904a0d17ad99e5fe2aeb91c17432dbe166ba1950664e3a9f86
radarr 5.14.0.9383 sha256:3329fbf778701cf53703b342b3a84da31caafec970ef9310be5723dd057666dc
radarr 5.28.0.10274 sha256:c984533510abe0219a70e80d15bd0d212b7df21baa0913759c4ce6cc9092240b
radarr 6.0.4.10291 sha256:c8a55bd83672d3b63dc20edf325277ce7dc3b69d4400568cc5bbc9e6a227ebf4
radarr 6.4.4.10685 sha256:7a20f20de63706eee2ff6e4ac1f989a70c961f456aa47ccb6c78f2bb7657d9ae
radarr 7.0.3.10918 sha256:77dff080a4596fc5d13ed3af0753aa34747d7b600b8d7b831b6f5bb9e1cbeb9b
radarr 7.1.2.11103 sha256:70ac2568d013c5dbdd19c4d44096aa21bf6bd4f72df1c0acbb5a032074b3ca3d
sonarr 4.0.0.741 sha256:b1eeafb10a3eaa151694e3dd893c136d745c5d61ebbe9c731e65ca336a39a117
sonarr 4.0.5.1710 sha256:782a911f0f3e9ad3a9cf39292e1d43b8a184cb989d7edc4abc8d8480b221b5aa
sonarr 4.0.9.2244 sha256:db80ed8022dd15143644752a57db0553e48e23e3da54bdb9833d28ff89206a3c
sonarr 4.0.15.2941 sha256:fbe67c25693dc5f3de220c5691f374576ae265df782c16918cc071b630490bd7
sonarr 4.0.19.2979 sha256:82172b363f9eddc02aca544f880a044f2ceb9aaf190bc87e4454e2f705eb91d0
sonarr 4.0.20.3014 sha256:44b06045a98bc1f237b9ffefc4b28dab64cb29305e4a2a94875ae93b5224e4cc
"
net=predatarr-filter-versions
down() { docker ps -aq --filter "label=$net" | xargs -r docker rm -fv >/dev/null; docker network rm "$net" >/dev/null 2>&1 || true; }
trap down EXIT
down
docker network create --internal "$net" >/dev/null
list=
while read -r app version digest; do
  [ -n "$app" ] || continue
  # Radarr 5 reads its key from the file alone.
  docker run -d --label "$net" --network "$net" --name "$app-$version" --memory 700m -e PUID=1000 -e PGID=1000 \
    --entrypoint sh "linuxserver/$app@$digest" -c \
    "mkdir -p /config && echo '<Config><ApiKey>$key</ApiKey><LogLevel>error</LogLevel><AnalyticsEnabled>False</AnalyticsEnabled></Config>' > /config/config.xml && chown -R 1000:1000 /config && exec /init" >/dev/null
  list="$list $app:$version"
done <<EOT
$images
EOT
docker run --rm --read-only --cap-drop ALL --security-opt no-new-privileges --user "$(id -u):$(id -g)" --network "$net" \
  -e PYTHONDONTWRITEBYTECODE=1 -e "KEY=$key" -v "$PWD":/probe:ro,Z -v "$out":/out:Z \
  python:3.14-alpine@sha256:9d944bbbe74e157fd2489f44c5217fdf29c5edde90a11f1a99626570ae0ce193 \
  python3 /probe/record.py $list
