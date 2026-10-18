#!/bin/sh
# make-media.sh: write the E2E library into /media. Idempotent.
set -eu
umask 022
tmp=$(mktemp -d)
printf '1\n00:00:00,000 --> 00:00:00,900\nHallo\n' > "$tmp/sub.srt"

# mkv <path> <audio langs, comma-separated> [embedded subtitle langs, comma-separated]
mkv() {
  out=$1 audio=$2 subs=${3:-}
  [ -s "$out" ] && return 0
  mkdir -p "$(dirname "$out")"
  set -- -f lavfi -i "testsrc=size=160x90:rate=10:duration=1"
  maps="-map 0:v"
  meta=""
  i=1 a=0
  for lang in $(echo "$audio" | tr ',' ' '); do
    set -- "$@" -f lavfi -t 1 -i "anullsrc=r=8000:cl=mono"
    maps="$maps -map $i:a"
    meta="$meta -metadata:s:a:$a language=$lang"
    i=$((i + 1)) a=$((a + 1))
  done
  s=0
  for lang in $(echo "$subs" | tr ',' ' '); do
    set -- "$@" -i "$tmp/sub.srt"
    maps="$maps -map $i:s"
    meta="$meta -metadata:s:s:$s language=$lang"
    i=$((i + 1)) s=$((s + 1))
  done
  # shellcheck disable=SC2086 # maps/meta are intentionally word-split
  ffmpeg -loglevel error -y "$@" $maps -c:v libx264 -preset ultrafast -crf 45 -c:a aac -c:s srt $meta "$out"
  echo "made $out"
}

M=/media/movies
mkv "$M/The Matrix (1999)/The Matrix (1999) Bluray-1080p.mkv" eng
mkv "$M/Inception (2010)/Inception (2010) Bluray-1080p German DL.mkv" ger,eng
mkv "$M/Spirited Away (2001)/Spirited Away (2001) Bluray-1080p.mkv" jpn ger
mkv "$M/Amelie (2001)/Amelie (2001) Bluray-1080p.mkv" eng
mkv "$M/Das Boot (1981)/Das.Boot.1981.German.1080p.BluRay.x264.mkv" und
mkv "$M/Parasite (2019)/Parasite (2019) Bluray-1080p.mkv" kor
cp "$tmp/sub.srt" "$M/Parasite (2019)/Parasite (2019) Bluray-1080p.de.srt"
mkdir -p "$M/The Godfather (1972)"

T=/media/tv
mkv "$T/Breaking Bad/Season 01/Breaking Bad - S01E01 - Pilot Bluray-1080p.mkv" eng
cp "$tmp/sub.srt" "$T/Breaking Bad/Season 01/Breaking Bad - S01E01 - Pilot Bluray-1080p.de.srt"
mkv "$T/Breaking Bad/Season 01/Breaking Bad - S01E02 - Cats in the Bag Bluray-1080p.mkv" eng
mkv "$T/Dark/Season 01/Dark - S01E01 - Secrets Bluray-1080p.mkv" ger

rm -rf "$tmp"
echo "media ready"
