set -u
apk add --no-cache ffmpeg >/dev/null 2>&1
mkdir -p /tmp/ref && cd /tmp/ref
ffmpeg -v error -i /dump/ref_in.mkv -map 0:v:0 -map 0:a:0 -c copy -f hls -hls_time 4 -hls_playlist_type vod -hls_segment_type fmp4 -hls_fmp4_init_filename init.mp4 -hls_segment_filename 'seg%d.m4s' index.m3u8
echo "== reference HLS fMP4 made by ffmpeg itself, local files: from 4.5 s"
ffmpeg -v warning -stats -ss 4.5 -i /tmp/ref/index.m3u8 -map 0:v:0 -f null - 2>&1 | tr '\r' '\n' | grep -v CRLF | tail -3
echo "== same, whole"
ffmpeg -v warning -stats -i /tmp/ref/index.m3u8 -map 0:v:0 -f null - 2>&1 | tr '\r' '\n' | grep -v CRLF | tail -2
