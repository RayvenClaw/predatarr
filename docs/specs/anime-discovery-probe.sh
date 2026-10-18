#!/bin/sh
# Probes the third-party sources named in docs/specs/anime-discovery.md §3.
# Runs in a throwaway container; mount only this directory, read-only:
#
#   docker run --rm --security-opt no-new-privileges -v "$PWD/docs/specs":/probe:ro,Z \
#     alpine:3.22@sha256:5291449c3df73caf6ed85e649dec1b9e818b39a5d8c871e97afc13e9cd5e8fa8 \
#     sh /probe/anime-discovery-probe.sh
#
# Exits non-zero if a required source (AniList, ARM, Kometa, Fribb) fails.
# Kitsu and Jikan are fallbacks: their failures are reported, not fatal.
set -u
apk add --no-cache curl jq >/dev/null 2>&1 || { echo "FAIL: apk add curl jq"; exit 1; }

failed=0
ok() { echo "ok    $*"; }
warn() { echo "warn  $*"; }
bad() { echo "FAIL  $*"; failed=1; }
get() { curl -sS --proto =https --max-time 45 --max-filesize 33554432 -A predatarr-probe "$@"; }

# AniList: the exact §4.1 query, first page of the current window.
from=$(date -u -d "@$(($(date +%s) - 14 * 86400))" +%Y%m%d)
to=$(($(date +%Y) + 1))0701
body=$(jq -n --arg from "$from" --arg to "$to" '{
  query: "query Upcoming($page:Int!,$from:FuzzyDateInt!,$to:FuzzyDateInt!){Page(page:$page,perPage:50){pageInfo{hasNextPage} media(type:ANIME,isAdult:false,status_in:[NOT_YET_RELEASED,RELEASING],startDate_greater:$from,startDate_lesser:$to,format_in:[TV,TV_SHORT,ONA,OVA,SPECIAL,MOVIE],sort:[START_DATE,ID]){id idMal title{romaji english native} synonyms format status(version:2) countryOfOrigin isAdult source(version:3) genres tags{name rank isAdult} studios(isMain:true){nodes{name}} startDate{year month day} season seasonYear episodes popularity coverImage{large} siteUrl relations{edges{relationType(version:2) node{id type format}}}}}}",
  variables: {page: 1, from: ($from|tonumber), to: ($to|tonumber)}}')
if get -D /tmp/h -o /tmp/al.json https://graphql.anilist.co -H 'Content-Type: application/json' \
     -H 'Accept: application/json' --data "$body" \
   && [ "$(jq '.errors == null and (.data.Page.media | length) > 0' /tmp/al.json)" = true ]; then
  limit=$(awk -F': ' 'tolower($1)=="x-ratelimit-limit"{print $2}' /tmp/h | tr -d '\r')
  hosts=$(jq -r '[.data.Page.media[].coverImage.large // empty | split("/")[2]] | unique | join(",")' /tmp/al.json)
  ok "AniList: $(jq '.data.Page.media|length' /tmp/al.json) entries, $(wc -c </tmp/al.json) bytes, rate limit ${limit:-?}/min, cover hosts: $hosts"
else
  bad "AniList: $(head -c 300 /tmp/al.json 2>/dev/null)"
fi

# ARM: Frieren S1 and S3 must share a TVDB id with seasons 1 and 3.
if get -o /tmp/arm.json -X POST -H 'Content-Type: application/json' \
     --data '[{"anilist":154587},{"anilist":209939},{"anilist":198966}]' https://arm.haglund.dev/api/v2/ids \
   && [ "$(jq '.[0].thetvdb == .[1].thetvdb and .[0]["thetvdb-season"] == 1 and .[1]["thetvdb-season"] == 3' /tmp/arm.json)" = true ]; then
  ok "ARM: Frieren S1/S3 -> tvdb $(jq '.[0].thetvdb' /tmp/arm.json) S1/S3; Dandadan S3 tvdb=$(jq '.[2].thetvdb' /tmp/arm.json)"
else
  bad "ARM: $(head -c 300 /tmp/arm.json 2>/dev/null)"
fi

# Offline lists.
if get -o /tmp/kometa.json https://raw.githubusercontent.com/Kometa-Team/Anime-IDs/master/anime_ids.json \
   && n=$(jq 'length' /tmp/kometa.json) && [ "$n" -gt 10000 ]; then
  ok "Kometa Anime-IDs: $n entries, $(wc -c </tmp/kometa.json) bytes"
else
  bad "Kometa Anime-IDs"
fi
if get -o /tmp/fribb.json https://raw.githubusercontent.com/Fribb/anime-lists/master/anime-list-mini.json \
   && n=$(jq 'length' /tmp/fribb.json) && [ "$n" -gt 10000 ]; then
  updated=$(get 'https://api.github.com/repos/Fribb/anime-lists/commits?per_page=1' | jq -r '.[0].commit.committer.date')
  ok "Fribb anime-lists: $n entries, $(wc -c </tmp/fribb.json) bytes, last commit $updated"
else
  bad "Fribb anime-lists"
fi

# Fallbacks.
if get -o /tmp/kitsu.json -H 'Accept: application/vnd.api+json' \
     'https://kitsu.io/api/edge/anime?filter%5Bstatus%5D=upcoming&filter%5Bsubtype%5D=TV&page%5Blimit%5D=20' \
   && [ "$(jq '(.data | length) > 0' /tmp/kitsu.json)" = true ]; then
  stray=$(jq '[.data[] | select(.attributes.status != "upcoming")] | length' /tmp/kitsu.json)
  hosts=$(jq -r '[.data[].attributes.posterImage.small // empty | split("/")[2]] | unique | join(",")' /tmp/kitsu.json)
  ok "Kitsu: $(jq '.data|length' /tmp/kitsu.json) entries, $stray not 'upcoming' despite the filter, cover hosts: $hosts"
else
  warn "Kitsu (fallback) unavailable"
fi
if get -o /tmp/jikan.json 'https://api.jikan.moe/v4/seasons/upcoming?filter=tv&limit=5' \
   && [ "$(jq '(.data | length) > 0' /tmp/jikan.json)" = true ]; then
  hosts=$(jq -r '[.data[].images.jpg.image_url // empty | split("/")[2]] | unique | join(",")' /tmp/jikan.json)
  ok "Jikan: $(jq '.data|length' /tmp/jikan.json) entries, cover hosts: $hosts"
else
  warn "Jikan (opt-in fallback) unavailable"
fi

[ "$failed" -eq 0 ] && echo "probe: required sources ok" || echo "probe: a required source failed"
exit "$failed"
