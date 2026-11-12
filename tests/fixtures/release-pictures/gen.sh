#!/bin/sh
# Archives holding pictures, for the release pictures of the manual search (docs/specs/indexer-proxy.md
# §8.8 "Inside archives"). Made by the vendors' own tools, not by our code:
#   - RARLAB rar 7.23 (fetched once, hash below, the same tarball as ../rar-enc/gen.sh):
#       wget https://www.rarlab.com/rar/rarlinux-x64-723.tar.gz
#   - 7-Zip (7zz) and Info-ZIP (zip) from Alpine's packages.
# Throwaway container (/dl holds the tarball; the network is only for apk):
#   docker run --rm --cap-drop ALL --cap-add CHOWN --cap-add DAC_OVERRIDE --cap-add FOWNER \
#     --cap-add SETUID --cap-add SETGID --security-opt no-new-privileges \
#     -v "$PWD/tests/fixtures":/f:Z -v "$DL":/dl:ro,Z alpine:3.24 \
#     sh -c 'apk add --no-cache 7zip zip gcompat >/dev/null && sh /f/release-pictures/gen.sh'
# Inputs: ../images (pictures), ../rar-enc/film.mkv (a film) and ../rar-enc/notes.txt (text).
# Passwords (test data only): R = "bilder-ß1" (in the release title as {{…}}), S = "s7-pics".
set -eu
export LC_ALL=C.UTF-8
echo "759b4b6aa0d9f77131882162951193f3a0e54bf60e1d8dc4255aa308accab588  /dl/rarlinux-x64-723.tar.gz" | sha256sum -c
mkdir -p /tmp/r && tar xzf /dl/rarlinux-x64-723.tar.gz -C /tmp/r
RAR=/tmp/r/rar/rar
OUT=/f/release-pictures
rm -f "$OUT"/*.rar "$OUT"/*.7z "$OUT"/*.zip
W=/tmp/w && rm -rf $W && mkdir -p $W/Screens
cp /f/rar-enc/film.mkv /f/rar-enc/notes.txt $W/
cp /f/images/demo.png $W/Screens/shot1.png
cp /f/images/sample.jpg $W/Screens/shot2.jpg
cp /f/images/sample.webp $W/cover.webp
cp /f/images/sample.gif $W/poster.gif
cp /f/images/sample.bmp $W/back.bmp
cp /f/images/sample.svg $W/logo.svg
cd $W
# RAR 5, headers and data encrypted (-hp), compressed (-m3), over volumes: a film and two screenshots.
$RAR a -idq -ma5 -m3 -v40k "-hpbilder-ß1" "$OUT/pics_rar5.rar" film.mkv Screens/shot1.png Screens/shot2.jpg notes.txt
# 7z, AES with encrypted headers, LZMA2, not solid (a solid one is refused, as for a stream).
7zz a -bd -y -m0=LZMA2:d=64k -ms=off -mhe=on "-ps7-pics" "$OUT/pics_aes.7z" cover.webp poster.gif notes.txt >/dev/null
# ZIP, deflated: a picture, and an SVG that is never taken.
zip -q -9 "$OUT/pics.zip" back.bmp logo.svg notes.txt
ls -l "$OUT"
