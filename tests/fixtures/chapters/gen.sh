set -eu
apk add --no-cache ffmpeg >/dev/null 2>&1
cd /out
cat > chapters.ffmeta <<'META'
;FFMETADATA1
[CHAPTER]
TIMEBASE=1/1000
START=0
END=1200
title=Recap
[CHAPTER]
TIMEBASE=1/1000
START=1200
END=3000
title=Opening
[CHAPTER]
TIMEBASE=1/1000
START=3000
END=5000
title=Episode <i>one</i>
[CHAPTER]
TIMEBASE=1/1000
START=5000
END=6000
title=End Credits
META
V="-f lavfi -i testsrc2=size=320x180:rate=24:duration=6"
A="-f lavfi -i sine=frequency=440:sample_rate=48000:duration=6"
# one H.264 + AAC film, the chapters written into three containers
ffmpeg -v error -y $V $A -i chapters.ffmeta -map 0:v -map 1:a -map_metadata 2 -map_chapters 2 \
  -c:v libx264 -crf 38 -preset veryfast -g 24 -keyint_min 24 -sc_threshold 0 -bf 2 -pix_fmt yuv420p \
  -c:a aac -b:a 64k -shortest chapters.mkv
ffmpeg -v error -y -i chapters.mkv -map 0:v -map 0:a -map_chapters 0 -c copy chapters.mp4
ffmpeg -v error -y -i chapters.mkv -map 0:v -map 0:a -map_chapters 0 -c copy chapters.mov
for f in chapters.mkv chapters.mp4 chapters.mov; do ffprobe -v error -show_chapters -of json $f > $f.chapters.json; done
ls -l /out
