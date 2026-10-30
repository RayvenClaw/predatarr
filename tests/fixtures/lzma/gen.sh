#!/bin/sh
# Regenerates the LZMA fixtures with xz (reference encoder). Run in a throwaway container:
#   docker run --rm -v "$PWD/tests/fixtures/lzma":/w:Z -w /w alpine:3.22 sh -c 'apk add --no-cache xz && sh gen.sh'
set -e
# inputs: text-like, repetitive, incompressible (fixed-seed LCG), empty
awk 'BEGIN{s=12345;for(i=0;i<12000;i++){s=(s*1103515245+12345)%2147483648;printf "%s ", substr("alpha beta gamma delta epsilon zeta eta theta iota kappa",1+(s%7)*6,5+(s%3))}}' > text.bin
awk 'BEGIN{for(i=0;i<20000;i++)printf "abcabcabd"}' > rep.bin
head -c 20000 /dev/urandom > rand.bin
: > empty.bin
for f in text rep rand empty; do
  # .lzma (alone) with different lc/lp/pb and dictionary sizes
  xz --format=lzma --lzma1=dict=64KiB,lc=3,lp=0,pb=2 -c $f.bin > $f.d64k.lzma
  xz --format=lzma --lzma1=dict=4KiB,lc=0,lp=2,pb=0 -c $f.bin > $f.lp2.lzma
  xz --format=lzma --lzma1=dict=1MiB,lc=4,lp=0,pb=4 -c $f.bin > $f.lc4.lzma
  # raw LZMA2
  xz --format=raw --lzma2=dict=64KiB -c $f.bin > $f.d64k.lzma2
  xz --format=raw --lzma2=dict=4KiB,lc=1,lp=1,pb=1 -c $f.bin > $f.small.lzma2
done
