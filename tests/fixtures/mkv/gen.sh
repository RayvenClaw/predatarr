set -eu
apk add --no-cache ffmpeg >/dev/null 2>&1
cd /out
cat > subs.srt <<'SRT'
1
00:00:00,500 --> 00:00:02,000
Hello <i>world</i>

2
00:00:03,000 --> 00:00:05,500
Second line
with a break
SRT
V="-f lavfi -i testsrc2=size=320x180:rate=24:duration=6"
A="-f lavfi -i sine=frequency=440:sample_rate=48000:duration=6"
ffmpeg -v error -y $V $A $A -i subs.srt -map 0:v -map 1:a -map 2:a -map 3:s \
  -c:v libx264 -crf 38 -preset veryfast -g 24 -keyint_min 24 -sc_threshold 0 -bf 2 -pix_fmt yuv420p \
  -c:a:0 aac -b:a:0 64k -c:a:1 ac3 -b:a:1 96k -c:s webvtt -metadata:s:a:0 language=eng -metadata:s:a:1 language=deu \
  -shortest h264_aac_ac3_srt.mkv
ffmpeg -v error -y $V $A -map 0:v -map 1:a -c:v libx265 -preset ultrafast \
  -x265-params crf=38:keyint=24:min-keyint=24:bframes=2:scenecut=0:log-level=error -pix_fmt yuv420p -tag:v hvc1 \
  -c:a libopus -b:a 48k -shortest hevc_opus.mkv
ffmpeg -v error -y $V $A -map 0:v -map 1:a -c:v libsvtav1 -crf 50 -preset 10 -g 24 -pix_fmt yuv420p \
  -c:a flac -shortest av1_flac.mkv
for f in h264_aac_ac3_srt hevc_opus av1_flac; do
  ffprobe -v error -show_format -show_streams -of json $f.mkv > $f.streams.json
  ffprobe -v error -select_streams v:0 -show_entries packet=pts,dts,duration,size,flags -of csv=p=0 $f.mkv > $f.video-packets.csv
  ffprobe -v error -select_streams a:0 -show_entries packet=pts,dts,duration,size,flags -of csv=p=0 $f.mkv > $f.audio0-packets.csv
done
ls -l /out
