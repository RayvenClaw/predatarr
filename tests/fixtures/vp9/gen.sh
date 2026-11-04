set -eu
apk add --no-cache ffmpeg >/dev/null 2>&1
cd /out
V="-f lavfi -i testsrc2=size=320x180:rate=24:duration=6"
A="-f lavfi -i sine=frequency=440:sample_rate=48000:duration=6"
# VP9 8-bit 4:2:0 with Opus, in Matroska and MP4 (keyframe every 24 frames)
ffmpeg -v error -y $V $A -map 0:v -map 1:a -c:v libvpx-vp9 -crf 45 -b:v 0 -g 24 -keyint_min 24 -pix_fmt yuv420p -deadline realtime -cpu-used 8 \
  -c:a libopus -b:a 48k -shortest vp9_opus.mkv
ffmpeg -v error -y -i vp9_opus.mkv -map 0:v -map 0:a -c copy vp9_opus.mp4
# Vorbis in Matroska: not playable here (no browser plays Vorbis in fragmented MP4), kept to test the refusal
ffmpeg -v error -y $V $A -map 0:v -map 1:a -c:v libx264 -crf 38 -preset veryfast -g 24 -pix_fmt yuv420p -c:a libvorbis -q:a 0 -shortest h264_vorbis.mkv
for f in vp9_opus.mkv vp9_opus.mp4; do ffprobe -v error -select_streams v:0 -show_entries stream=codec_name,profile,level,width,height -of json $f > $f.video.json; done
ls -l /out
