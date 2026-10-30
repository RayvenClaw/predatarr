#!/bin/sh
# Regenerates the 7z fixtures with 7-Zip (the reference implementation). Run in a throwaway container:
#   docker run --rm -v "$PWD/tests/fixtures":/f:Z -w /f/7z alpine:3.22 sh -c 'apk add --no-cache 7zip && sh gen.sh'
set -e
rm -rf in *.7z *.7z.0* *.slt && mkdir in
awk 'BEGIN{s=12345;for(i=0;i<9000;i++){s=(s*1103515245+12345)%2147483648;printf "%s ", substr("alpha beta gamma delta epsilon zeta eta theta iota kappa",1+(s%7)*6,5+(s%3))}}' > in/a.txt
head -c 8000 /dev/urandom > in/b.bin
# code-like: E8/E9 with small operands whose high byte is 00 or FF
awk 'BEGIN{s=99;n=0;while(n<60000){s=(s*1103515245+12345)%2147483648;r=int(s/65536)%256;
  if(r%5==0){printf "%c",232+int(r/128);for(k=0;k<3;k++){s=(s*1103515245+12345)%2147483648;printf "%c",int(s/65536)%(k==2?4:256)};printf "%c",(r%2?0:255);n+=5}
  else {printf "%c",r;n+=1}}}' LC_ALL=C > in/c.bin
# delta-friendly: 16-bit little endian ramps
awk 'BEGIN{for(i=0;i<15000;i++){v=(i*37)%65536;printf "%c%c",v%256,int(v/256)}}' LC_ALL=C > in/d.raw
printf "\032\105\337\243" > in/film.mkv
awk 'BEGIN{s=5;for(i=0;i<70000;i++){s=(s*1103515245+12345)%2147483648;printf "%c",int(s/65536)%256}}' LC_ALL=C >> in/film.mkv
echo "release notes" > in/nfo.txt
: > in/empty.txt
mkdir in/sub && cp in/a.txt in/sub/a2.txt

z() { name=$1; shift; 7zz a -bd -y "$@" "$name" >/dev/null; 7zz l -slt "$name" > "${name%%.7z*}.slt" 2>&1 || true; }
(cd in && 7zz a -bd -y -mx0 ../copy.7z a.txt nfo.txt b.bin >/dev/null)
(cd in && 7zz a -bd -y -m0=LZMA -ms=off ../lzma.7z a.txt nfo.txt b.bin >/dev/null)
(cd in && 7zz a -bd -y -m0=LZMA2 -mhc=off ../lzma2plain.7z a.txt c.bin >/dev/null)
(cd in && 7zz a -bd -y -m0=LZMA2:d=64k -ms=on ../solid.7z a.txt nfo.txt c.bin d.raw >/dev/null)
(cd in && 7zz a -bd -y -m0=BCJ -m1=LZMA2 ../bcj.7z c.bin >/dev/null)
(cd in && 7zz a -bd -y -m0=Delta:2 -m1=LZMA2 ../delta.7z d.raw >/dev/null)
(cd in && 7zz a -bd -y -mx0 ../mixed.7z empty.txt sub a.txt >/dev/null)
(cd in && 7zz a -bd -y -m0=LZMA2:d=16k -v20k ../multi.7z a.txt c.bin >/dev/null)
(cd in && 7zz a -bd -y -mx0 -v9k ../multicopy.7z a.txt b.bin >/dev/null)
(cd in && 7zz a -bd -y -ppass -mhe=on ../aes.7z a.txt >/dev/null)
(cd in && 7zz a -bd -y -m0=BCJ2 -m1=LZMA -m2=LZMA -m3=LZMA ../bcj2.7z c.bin >/dev/null)
(cd in && 7zz a -bd -y -m0=PPMd ../ppmd.7z a.txt >/dev/null)
(cd in && 7zz a -bd -y -mx0 ../film_copy.7z film.mkv nfo.txt >/dev/null)
(cd in && 7zz a -bd -y -m0=LZMA2:d=64k ../film_lzma2.7z film.mkv nfo.txt >/dev/null)
(cd in && 7zz a -bd -y -mx0 -v30k ../film_split.7z film.mkv >/dev/null)
# the streaming end-to-end test plays the real Matroska fixture out of 7z archives
mkdir -p /tmp/s && cp ../mkv/h264_aac_ac3_srt.mkv /tmp/s/Film.mkv
(cd /tmp/s && 7zz a -bd -y -mx0 /f/7z/streamfilm_copy.7z Film.mkv >/dev/null)
(cd /tmp/s && 7zz a -bd -y -m0=LZMA2:d=1m /f/7z/streamfilm_lzma2.7z Film.mkv >/dev/null)
for f in *.7z *.7z.001; do [ -f "$f" ] && 7zz l -slt "$f" > "${f%%.7z*}.slt" 2>&1 || true; done
