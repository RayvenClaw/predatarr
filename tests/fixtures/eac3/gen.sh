#!/bin/sh
# E-AC-3 streams made by ffmpeg's own encoder from synthetic tones (no third-party content), and
# what ffmpeg's decoder makes of each (16-bit, its channel order L R C LFE Ls Rs). Run in a throwaway
# container with this directory mounted at /o (docs/specs/streaming-probe/README.md):
#   docker run --rm --network none -u 0:0 -v $PWD/tests/fixtures/eac3:/o:Z --entrypoint sh \
#     predatarr-e2e-media:local /o/gen.sh
set -eu
cd /o
# Tones a few semitones apart per channel, with a slow tremolo, 0.25 s.
tone() { echo "0.3*sin(2*PI*$1*t)*(0.6+0.4*sin(2*PI*3*t))"; }
make() {
  name=$1 rate=$2 layout=$3 rate_k=$4 expr=$5
  ffmpeg -v error -y -f lavfi -i "aevalsrc=exprs=$expr:s=$rate:c=$layout:d=0.25" -c:a eac3 -b:a "$rate_k" -f eac3 "$name.eac3"
  ffmpeg -v error -y -f eac3 -i "$name.eac3" -f s16le -c:a pcm_s16le "$name.s16"
}
S="$(tone 440)|$(tone 554)"
F="$(tone 440)|$(tone 554)|$(tone 659)|$(tone 110)|$(tone 740)|$(tone 880)"
make s48_96k 48000 stereo 96k "$S"
make s48_256k 48000 stereo 256k "$S"
make s44_192k 44100 stereo 192k "$S"
make s32_64k 32000 stereo 64k "$S"
make m48_64k 48000 mono 64k "$(tone 440)"
make c51_48_192k 48000 5.1 192k "$F"
make c51_48_640k 48000 5.1 640k "$F"
make c51_44_384k 44100 5.1 384k "$F"
make c51_32_256k 32000 5.1 256k "$F"
