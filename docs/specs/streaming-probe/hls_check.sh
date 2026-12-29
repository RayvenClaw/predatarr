set -u
apk add --no-cache ffmpeg curl jq >/dev/null 2>&1
B=http://127.0.0.1:18797
J='content-type: application/json'
curl -s -c /tmp/jar -H "Origin: $B" -H "$J" -d '{"username":"admin","password":"demo-password-123"}' $B/api/v1/auth/login >/dev/null
COOKIE=$(awk '/predatarr_session/ {printf "%s=%s", $6, $7}' /tmp/jar)
curl -s -b /tmp/jar -H "Origin: $B" -H "$J" -d '{"q":"Demo Film"}' $B/api/v1/search > /tmp/search.json
IX=$(jq -r '.indexers[0].id' /tmp/search.json)
for i in 0 1; do
  TITLE=$(jq -r ".releases[$i].title" /tmp/search.json)
  TOKEN=$(jq -r ".releases[$i].download" /tmp/search.json | awk -F/ '{print $NF}')
  echo "=== $TITLE"
  R=$(curl -s -b /tmp/jar -H "Origin: $B" -H "$J" -d "{\"indexer\":$IX,\"token\":\"$TOKEN\"}" $B/api/v1/nzb-library)
  E=$(echo "$R" | jq -r .id)
  curl -s -b /tmp/jar -X PUT -H "Origin: $B" -H "$J" -o /dev/null $B/api/v1/nzb-library/$E/offline
  for n in $(seq 1 300); do
    [ "$(curl -s -b /tmp/jar $B/api/v1/nzb-library | jq -r ".[] | select(.id == $E) | .offline.state")" = done ] && break; sleep 0.2
  done
  ID=$(curl -s -b /tmp/jar -X POST -H "Origin: $B" -H "$J" $B/api/v1/nzb-library/$E/stream | jq -r .id)
  for n in $(seq 1 100); do
    P=$(curl -s -b /tmp/jar $B/api/v1/stream/$ID | jq -r .phase); [ "$P" = ready ] || [ "$P" = failed ] && break; sleep 0.2
  done
  echo "phase=$P"
  curl -s -b /tmp/jar $B/api/v1/stream/$ID | jq -c '.ready | {segments, video_codec, audio: [.audio[].codec], subs: (.subtitles|length), health: .health.verdict}'
  for A in 0 1; do
    echo "--- audio=$A full decode via ffmpeg's HLS demuxer"
    ffprobe -v error -headers "Cookie: $COOKIE
" -show_entries stream=codec_name,codec_type,width,height -of compact=p=0 "$B/api/v1/stream/$ID/master.m3u8?audio=$A" 2>&1 | head -4
    out=$(ffmpeg -v warning -headers "Cookie: $COOKIE
" -i "$B/api/v1/stream/$ID/master.m3u8?audio=$A" -map 0:v:0 -map 0:a:0 -f null - 2>&1)
    echo "decode messages: [$out]"
  done
  echo "--- seek to 4.5 s (second segment) and decode 1 s"
  ffmpeg -v error -headers "Cookie: $COOKIE
" -ss 4.5 -i "$B/api/v1/stream/$ID/master.m3u8?audio=0" -t 1 -f null - 2>&1 | head -3; echo "seek exit=$?"
  curl -s -b /tmp/jar -X DELETE -H "Origin: $B" -H "$J" -o /dev/null -w "delete=%{http_code}\n" $B/api/v1/stream/$ID
done
