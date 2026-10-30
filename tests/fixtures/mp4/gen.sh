set -eu
apk add --no-cache ffmpeg >/dev/null 2>&1
cd /out
V="-f lavfi -i testsrc2=size=320x180:rate=24:duration=6"
A="-f lavfi -i sine=frequency=440:sample_rate=48000:duration=6"
H264="-c:v libx264 -crf 38 -preset veryfast -g 24 -keyint_min 24 -sc_threshold 0 -bf 2 -pix_fmt yuv420p"
# moov first (faststart), B-frames, so an edit list is written
ffmpeg -v error -y $V $A -map 0:v -map 1:a $H264 -c:a aac -b:a 64k -shortest -movflags +faststart h264_aac_faststart.mp4
# moov last (no faststart), two audio tracks
ffmpeg -v error -y $V $A $A -map 0:v -map 1:a -map 2:a $H264 -c:a:0 aac -b:a:0 64k -c:a:1 ac3 -b:a:1 96k -metadata:s:a:0 language=eng -metadata:s:a:1 language=deu -shortest h264_aac_ac3_moovend.mp4
ffmpeg -v error -y $V $A -map 0:v -map 1:a -c:v libx265 -preset ultrafast -x265-params crf=38:keyint=24:min-keyint=24:bframes=2:scenecut=0:log-level=error -pix_fmt yuv420p -tag:v hvc1 -c:a eac3 -b:a 96k -shortest hevc_eac3.mp4
ffmpeg -v error -y $V $A -map 0:v -map 1:a -c:v libsvtav1 -crf 50 -preset 10 -g 24 -pix_fmt yuv420p -c:a libopus -b:a 48k -shortest av1_opus.mp4
ffmpeg -v error -y $V $A -map 0:v -map 1:a $H264 -c:a aac -b:a 64k -shortest -f mov h264_aac.mov
for f in h264_aac_faststart.mp4 h264_aac_ac3_moovend.mp4 hevc_eac3.mp4 av1_opus.mp4 h264_aac.mov; do
  b=${f%.*}.${f##*.}
  ffprobe -v error -show_format -show_streams -of json $f > $b.streams.json
  ffprobe -v error -select_streams v:0 -show_entries packet=pts,dts,duration,size,pos,flags -of csv=p=0 $f > $b.video-packets.csv
  ffprobe -v error -select_streams a:0 -show_entries packet=pts,dts,duration,size,pos,flags -of csv=p=0 $f > $b.audio0-packets.csv
done
cp /dev/null /dev/null
ls -l /out
