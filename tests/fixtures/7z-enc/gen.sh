#!/bin/sh
# Regenerates the encrypted 7z fixtures with 7-Zip (the reference implementation). Throwaway container:
#   docker run --rm -v "$PWD/tests/fixtures":/f:Z -w /f/7z-enc alpine:3.22 sh -c 'apk add --no-cache 7zip && sh gen.sh'
# The inputs are the plain 7z fixtures' (../7z/in) and the Matroska fixture. Passwords (test data only):
#   P1 = "s3cret-ü" (a non-ASCII one: the key is derived from the UTF-16LE form), P2 = "second".
set -e
export LC_ALL=C.UTF-8
P1='s3cret-ü'
P2='second'
rm -f *.7z *.slt && IN=/f/7z/in
mkdir -p /tmp/s && cp /f/mkv/h264_aac_ac3_srt.mkv /tmp/s/Film.mkv
a() { out=$1; shift; (cd "$DIR" && 7zz a -bd -y "/f/7z-enc/$out" "$@" >/dev/null); }
DIR=$IN
a copy_aes.7z   -mx0 "-p$P1" a.txt b.bin nfo.txt
a lzma2_aes.7z  -m0=LZMA2:d=64k "-p$P1" a.txt c.bin
a solid_aes.7z  -m0=LZMA2:d=64k -ms=on "-p$P1" a.txt nfo.txt c.bin
a bcj_aes.7z    -m0=BCJ -m1=LZMA2 "-p$P1" c.bin
a delta_aes.7z  -m0=Delta:2 -m1=LZMA2 "-p$P1" d.raw
a hdr_copy_aes.7z  -mx0 -mhe=on "-p$P1" a.txt b.bin
a hdr_lzma2_aes.7z -m0=LZMA2:d=64k -mhe=on "-p$P2" a.txt c.bin
a hdr_only.7z   -mx0 -mhe=on "-p$P1" nfo.txt
DIR=/tmp/s
a film_copy_aes.7z  -mx0 "-p$P1" Film.mkv
a film_lzma2_aes.7z -m0=LZMA2:d=1m "-p$P1" Film.mkv
a film_hdr_aes.7z   -m0=LZMA2:d=1m -mhe=on "-p$P2" Film.mkv
a film_copy_split.7z -mx0 -v40k "-p$P1" Film.mkv
cd /f/7z-enc
for f in *.7z *.7z.001; do [ -f "$f" ] || continue
  case $f in hdr_copy*|hdr_lzma2*|hdr_only*|film_hdr*) p=$P1; case $f in hdr_lzma2*|film_hdr*) p=$P2;; esac;; *) p=$P1;; esac
  7zz l -slt "-p$p" "$f" > "${f%%.7z*}.slt" 2>&1 || true
done
ls -l
