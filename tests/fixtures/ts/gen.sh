set -eu
apk add --no-cache ffmpeg >/dev/null 2>&1
cd /out
V="-f lavfi -i testsrc2=size=256x144:rate=24:duration=14"
A="-f lavfi -i sine=frequency=440:sample_rate=48000:duration=14"
H264="-c:v libx264 -crf 40 -preset veryfast -g 24 -keyint_min 24 -sc_threshold 0 -bf 2 -pix_fmt yuv420p"
# 188-byte TS, H.264 with B-frames + AAC (ADTS)
ffmpeg -v error -y $V $A -map 0:v -map 1:a $H264 -c:a aac -b:a 48k -shortest -f mpegts h264_aac.ts
# 192-byte M2TS
ffmpeg -v error -y $V $A -map 0:v -map 1:a $H264 -c:a aac -b:a 48k -shortest -f mpegts -mpegts_m2ts_mode 1 h264_aac.m2ts
# HEVC + AC-3
ffmpeg -v error -y $V $A -map 0:v -map 1:a -c:v libx265 -preset ultrafast -x265-params crf=40:keyint=24:min-keyint=24:bframes=2:scenecut=0:log-level=error -pix_fmt yuv420p -c:a ac3 -b:a 96k -shortest -f mpegts hevc_ac3.ts
# H.264 + MP3, two audio languages is not needed here
ffmpeg -v error -y $V $A -map 0:v -map 1:a $H264 -c:a libmp3lame -b:a 64k -shortest -f mpegts h264_mp3.ts
# E-AC-3 and a second audio track (language tags)
ffmpeg -v error -y $V $A $A -map 0:v -map 1:a -map 2:a $H264 -c:a:0 aac -b:a:0 48k -c:a:1 eac3 -b:a:1 96k -metadata:s:a:0 language=eng -metadata:s:a:1 language=deu -shortest -f mpegts h264_aac_eac3.ts
# timestamps that do not start at 0, and ones that cross the 33-bit wrap (2^33/90000 = 95443.7 s)
ffmpeg -v error -y $V $A -map 0:v -map 1:a $H264 -c:a aac -b:a 48k -shortest -output_ts_offset 5000 -f mpegts h264_aac_offset.ts
ffmpeg -v error -y $V $A -map 0:v -map 1:a $H264 -c:a aac -b:a 48k -shortest -output_ts_offset 95440 -muxdelay 0 -f mpegts h264_aac_wrap.ts
for f in *.ts *.m2ts; do
  ffprobe -v error -show_format -show_streams -of json $f > $f.streams.json
  ffprobe -v error -select_streams v:0 -show_entries packet=pts,dts,duration,size,pos,flags -of csv=p=0 $f > $f.video-packets.csv
  ffprobe -v error -select_streams a:0 -show_entries packet=pts,dts,duration,size,pos,flags -of csv=p=0 $f > $f.audio0-packets.csv
done
ls -l /out | grep -E "\.(ts|m2ts)$"
