# Checks the H.264 encoder (src/codec/h264enc) against ffmpeg's decoder, which is only ever run
# inside a throwaway container. Two steps, both in containers, nothing on the host:
#
#   1. The encoder writes, for every case, the bitstream (Annex B .h264), its own reconstruction
#      (.yuv: the pictures a decoder must output) and the sha256 of that:
#        docker run --rm -u 0:0 --cap-drop ALL --security-opt no-new-privileges \
#          -v "$PWD":/src:Z -w /src -v predatarr_cargo-home:/cargo -v predatarr_cargo-target:/target \
#          -e CARGO_TARGET_DIR=/target/h264enc -e CARGO_INCREMENTAL=0 -e H264ENC_OUT=/src/tests/fixtures/h264enc \
#          predatarr-dev:local cargo test --locked --lib dump_for_ffmpeg -- --ignored
#      (add -e H264ENC_MATRIX=1 and another H264ENC_OUT outside the repo for the large matrix)
#   2. ffmpeg decodes each stream; every decoded picture must equal the reconstruction byte for byte,
#      and ffmpeg must print no warning at all:
#        docker run --rm --network none -v "$PWD/tests/fixtures/h264enc":/d:ro,Z alpine:3.22 sh /d/gen.sh
#      (needs network once to `apk add ffmpeg`: run it without --network none the first time)
#
# The .yuv files are not committed (they are large); the committed .sha256 is the hash of the .yuv.
set -eu
apk add --no-cache ffmpeg >/dev/null 2>&1
d=${1:-/d}
ok=0
bad=0
warn=0
for f in "$d"/*.h264; do
  n=${f%.h264}
  rm -f /tmp/out.yuv
  ffmpeg -nostdin -y -v error -i "$f" -f rawvideo -pix_fmt yuv420p /tmp/out.yuv 2>/tmp/err.txt || true
  if [ -s /tmp/err.txt ]; then warn=$((warn + 1)); echo "WARNING $n: $(head -c 300 /tmp/err.txt)"; fi
  if cmp -s /tmp/out.yuv "$n.yuv"; then ok=$((ok + 1)); else bad=$((bad + 1)); echo "MISMATCH $n: $(cmp /tmp/out.yuv "$n.yuv" 2>&1 | head -1) (ffmpeg $(wc -c </tmp/out.yuv) bytes, ours $(wc -c <"$n.yuv"))"; fi
done
echo "bit-exact: $ok, mismatching: $bad, with ffmpeg warnings: $warn"
[ "$bad" -eq 0 ] && [ "$warn" -eq 0 ]
