set -eu
apk add --no-cache ffmpeg >/dev/null 2>&1
cd /out
V="-f lavfi -i testsrc2=size=320x180:rate=24:duration=6"
A="-f lavfi -i sine=frequency=440:sample_rate=48000:duration=6"
H264="-c:v libx264 -crf 38 -preset veryfast -g 24 -keyint_min 24 -sc_threshold 0 -bf 2 -pix_fmt yuv420p"
ffmpeg -v error -y $V $A -map 0:v -map 1:a $H264 -c:a libmp3lame -b:a 64k -shortest h264_mp3.avi
ffmpeg -v error -y $V $A $A -map 0:v -map 1:a -map 2:a $H264 -c:a:0 aac -b:a:0 64k -c:a:1 ac3 -b:a:1 96k -metadata:s:a:0 language=eng -metadata:s:a:1 language=deu -shortest h264_aac_ac3.avi
ffmpeg -v error -y $V $A -map 0:v -map 1:a -c:v mpeg4 -vtag XVID -q:v 24 -g 24 -c:a libmp3lame -b:a 64k -shortest xvid_mp3.avi
for f in h264_mp3.avi h264_aac_ac3.avi xvid_mp3.avi; do
  ffprobe -v error -show_format -show_streams -of json $f > $f.streams.json
  ffprobe -v error -select_streams v:0 -show_entries packet=pts,dts,duration,size,pos,flags -of csv=p=0 $f > $f.video-packets.csv
  ffprobe -v error -select_streams a:0 -show_entries packet=pts,dts,duration,size,pos,flags -of csv=p=0 $f > $f.audio0-packets.csv
  ffprobe -v error -select_streams v:0 -show_entries frame=pkt_pos,pts,pkt_dts,pict_type -of csv=p=0 $f > $f.video-frames.csv
done
ls -l /out
