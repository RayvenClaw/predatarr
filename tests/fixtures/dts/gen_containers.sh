#!/bin/sh
# DTS tracks in the containers predatarr streams (tests/fixtures/{mkv,mp4,ts}/*dts*), made with ffmpeg 8.1's
# experimental dca encoder in a throwaway container, from the video of tests/fixtures/mkv/av1_flac.mkv:
#   docker run --rm --network none -u 0:0 -v $PWD/tests/fixtures:/f:Z -v /tmp/dtsfx:/o:Z --entrypoint sh \
#     predatarr-e2e-media:local /f/dts/gen_containers.sh
# The tone is 440 Hz in all six channels of a 5.1 layout, so that a listener (or probe) finds it in each.
# ffmpeg writes DTS into MP4 only as `mp4a` with an `esds` of object type 0xA9 (and "-strict unofficial").
set -eu
cd /o
TONE="-f lavfi -i sine=frequency=440:sample_rate=48000:duration=6"
PAN="pan=5.1(side)|FL=0.5*c0|FR=0.5*c0|FC=0.5*c0|LFE=0.5*c0|SL=0.5*c0|SR=0.5*c0"
DCA="-strict -2 -c:a dca -b:a 768k"
ffmpeg -v error -y -i /f/mkv/av1_flac.mkv $TONE -map 0:v -map 1:a -c:v copy -af "$PAN" $DCA -shortest av1_dts.mkv
V="-f lavfi -i testsrc2=size=320x180:rate=24:duration=6"
H264="-c:v libx264 -crf 38 -preset veryfast -g 24 -keyint_min 24 -sc_threshold 0 -bf 2 -pix_fmt yuv420p"
ffmpeg -v error -y $V $TONE -map 0:v -map 1:a $H264 -af "$PAN" $DCA -shortest -f mpegts h264_dts.ts
ffmpeg -v error -y $V $TONE -map 0:v -map 1:a $H264 -af "$PAN" $DCA -shortest -f matroska h264_dts_tmp.mkv
ffmpeg -v error -y -i h264_dts_tmp.mkv -c copy -strict unofficial h264_dts.mp4
rm h264_dts_tmp.mkv
ffmpeg -v error -y $V $TONE -map 0:v -map 1:a $H264 -af "$PAN" $DCA -shortest h264_dts.avi
# Frames that use ADPCM, which the decoder cannot yet decode (docs/specs/streaming.md §26.5):
ffmpeg -v error -y -i /f/mkv/av1_flac.mkv $TONE -map 0:v -map 1:a -c:v copy -af "$PAN" -strict -2 -c:a dca -dca_adpcm 1 -b:a 768k -shortest av1_dts_adpcm.mkv
ls -l
