#!/bin/sh
# A two-minute AV1 film for seek.cjs (docs/specs/streaming.md §44) whose every frame says what time it
# is: a white marker in a black band at the bottom moves 5 pixels a second, so a picture taken from
# the film can be read by a script. Keyframes every 2 s. Written as Matroska and, the same frames, as MP4.
# Run in a throwaway container; writes /out/seek_film.mkv and /out/seek_film.mp4:
#   docker run --rm -v <dir>:/out:Z -v $PWD/docs/specs/streaming-probe/seek_film.sh:/g.sh:ro,Z debian:13-slim sh /g.sh
# With `-e CODEC=h264` the same film as H.264 with B-frames and AAC (seek_h264.mkv, seek_h264.mp4), for a
# browser that has H.264: its decoder holds a lone picture back, which the AV1 one does not.
set -eu
apt-get update -qq >/dev/null
apt-get install -qq -y --no-install-recommends ffmpeg >/dev/null
cd /tmp
case "${CODEC:-av1}" in
  av1) NAME=seek_film; CODECS="-c:v libsvtav1 -preset 10 -crf 30 -g 48 -c:a libopus -b:a 64k" ;;
  h264) NAME=seek_h264; CODECS="-c:v libx264 -preset veryfast -pix_fmt yuv420p -bf 3 -crf 28 -g 48 -c:a aac -b:a 64k" ;;
  *) echo "CODEC is av1 or h264" >&2; exit 2 ;;
esac
ffmpeg -v error -y -f lavfi -i testsrc2=s=640x360:r=24:d=120 -f lavfi -i color=white:s=8x40:r=24:d=120 \
  -f lavfi -i sine=f=440:d=120 \
  -filter_complex "[0]drawbox=x=0:y=320:w=640:h=40:color=black:t=fill[bg];[bg][1]overlay=x='t*5':y=320:shortest=1[v]" \
  -map "[v]" -map 2 $CODECS "/out/$NAME.mkv"
ffmpeg -v error -y -i "/out/$NAME.mkv" -c copy -movflags +faststart "/out/$NAME.mp4"
ls -l "/out/$NAME.mkv" "/out/$NAME.mp4"
