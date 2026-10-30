# One more fixture for the browser test of the audio and subtitle menus: AV1 (which Playwright's
# Chromium can decode) with two audio tracks it can decode (FLAC, Opus) and a WebVTT subtitle.
# Run inside alpine with this directory mounted at /out:
#   docker run --rm -v "$PWD":/out:Z alpine:3.22 sh /out/gen_two_audio.sh
set -eu
apk add --no-cache ffmpeg >/dev/null 2>&1
cd /out
V="-f lavfi -i testsrc2=size=320x180:rate=24:duration=6"
A1="-f lavfi -i sine=frequency=440:sample_rate=48000:duration=6"
A2="-f lavfi -i sine=frequency=880:sample_rate=48000:duration=6"
ffmpeg -v error -y $V $A1 $A2 -i subs.srt -map 0:v -map 1:a -map 2:a -map 3:s \
  -c:v libsvtav1 -crf 50 -preset 10 -g 24 -pix_fmt yuv420p \
  -c:a:0 flac -c:a:1 libopus -b:a:1 48k -c:s webvtt \
  -metadata:s:a:0 language=eng -metadata:s:a:1 language=deu -metadata:s:s:0 language=eng \
  -shortest av1_two_audio_srt.mkv
ffprobe -v error -show_entries stream=index,codec_name,codec_type:stream_tags=language -of csv=p=0 av1_two_audio_srt.mkv
ls -l av1_two_audio_srt.mkv
