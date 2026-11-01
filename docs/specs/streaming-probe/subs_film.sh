#!/bin/sh
# A two-minute AV1 film muxed by the real mkvmerge, for subtitles.cjs: the repository's fixtures are
# seconds long and come from ffmpeg. Tracks: English SRT with the styling files really carry, the same
# name again, German ASS with zlib-compressed blocks and a drawing. All default (Matroska's own default).
# Run in a throwaway container; writes /out/subs_film.mkv:
#   docker run --rm -v <dir>:/out:Z -v $PWD/docs/specs/streaming-probe/subs_film.sh:/g.sh:ro,Z debian:13-slim sh /g.sh
set -eu
apt-get update -qq >/dev/null
apt-get install -qq -y --no-install-recommends ffmpeg mkvtoolnix >/dev/null
cd /tmp
srt=en.srt ass=de.ass
printf '[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,20,&H00FFFFFF,&H00FFFFFF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,1,0,2,10,10,10,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n' > $ass
: > $srt
n=1 t=5
while [ $t -lt 120 ]; do
  m=$(printf '%02d' $((t / 60))) s=$(printf '%02d' $((t % 60))) e=$(printf '%02d' $((t % 60 + 3)))
  printf '%d\n00:%s:%s,000 --> 00:%s:%s,000\n{\\an8}<font color="#ffff00">English %d</font>\n\n' $n $m $s $m $e $t >> $srt
  printf 'Dialogue: 0,0:%s:%s.00,0:%s:%s.00,Default,,0,0,0,,{\\i1}Deutsch %d{\\i0}\n' $m $s $m $e $t >> $ass
  printf 'Dialogue: 0,0:%s:%s.00,0:%s:%s.00,Default,,0,0,0,,{\\p1}m 0 0 l 100 0 100 100{\\p0}\n' $m $s $m $e >> $ass
  n=$((n + 1)) t=$((t + 10))
done
ffmpeg -v error -y -f lavfi -i testsrc2=s=320x180:r=24:d=120 -f lavfi -i sine=f=440:d=120 \
  -c:v libsvtav1 -preset 12 -crf 18 -g 48 -c:a libopus -b:a 64k film.mkv
mkvmerge -q -o /out/subs_film.mkv film.mkv \
  --language 0:en --track-name 0:English "$srt" \
  --language 0:en --track-name 0:English "$srt" \
  --language 0:de --track-name 0:Deutsch --compression 0:zlib "$ass"
mkvmerge -J /out/subs_film.mkv | grep -c '"codec": "SubStationAlpha"\|"codec": "SubRip/SRT"'
