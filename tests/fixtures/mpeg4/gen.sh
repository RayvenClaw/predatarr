# MPEG-4 part 2 test streams and their decoded pictures, made and checked with ffmpeg in a
# throwaway container (ffmpeg is never part of the product). Run:
#   docker run --rm -v "$PWD":/out:Z alpine:3.22 sh /out/gen.sh
# For every stream NAME.avi (or .mkv) the oracle NAME.framehash holds the SHA-256 of each decoded
# picture (planar Y, U, V, no padding) as `ffmpeg -idct xvid -flags +bitexact` decodes it, one
# line per picture; the decoder's pictures must hash identically.
set -eu
apk add --no-cache ffmpeg >/dev/null 2>&1
cd /out
T="-f lavfi -i testsrc2=size=128x96:rate=25:duration=0.8"
M="-f lavfi -i mandelbrot=size=128x96:rate=25"
N="-f lavfi -i testsrc2=size=128x96:rate=25:duration=0.8"
E="-c:v mpeg4 -vtag XVID -pix_fmt yuv420p"
enc() { # name, input args..., then encoder args (everything after -- goes to the encoder)
  n=$1; shift
  ffmpeg -v error -y "$@" "$n"
}
# 1. P pictures only, H.263 quantisation, whole-pel and half-pel vectors
enc p_only.avi $T $E -qscale:v 6 -g 10 -bf 0 -flags +aic
# 2. B pictures (direct, forward, backward and interpolated macroblocks)
enc bframes.avi $M -t 1.0 $E -qscale:v 6 -g 12 -bf 2
# 3. quarter-pel motion with B pictures
enc qpel_bf.avi $M -t 1.0 $E -qscale:v 6 -g 12 -bf 2 -flags +qpel
# 4. four vectors per macroblock (8x8) with quarter-pel, rate-distortion decisions
enc mv4_qpel.avi $M -t 1.0 $E -qscale:v 5 -g 12 -bf 1 -flags +qpel+mv4 -mbd rd
# 5. MPEG quantisation with the default matrices
enc mpegquant.avi $M -t 1.0 $E -qscale:v 6 -g 12 -bf 2 -mpeg_quant 1 -flags +aic
# 6. MPEG quantisation with custom matrices
enc matrices.avi $M -t 1.0 $E -qscale:v 5 -g 12 -bf 2 -mpeg_quant 1 \
  -intra_matrix "8,10,12,14,17,20,24,28,10,12,14,17,20,24,28,33,12,14,17,20,24,28,33,39,14,17,20,24,28,33,39,46,17,20,24,28,33,39,46,54,20,24,28,33,39,46,54,64,24,28,33,39,46,54,64,76,28,33,39,46,54,64,76,90" \
  -inter_matrix "16,18,20,22,24,26,28,30,18,20,22,24,26,28,30,32,20,22,24,26,28,30,32,34,22,24,26,28,30,32,34,36,24,26,28,30,32,34,36,38,26,28,30,32,34,36,38,40,28,30,32,34,36,38,40,42,30,32,34,36,38,40,42,44"
# 7. a size that is not a multiple of 16
enc odd_size.avi -f lavfi -i mandelbrot=size=100x76:rate=25 -t 1.0 $E -qscale:v 6 -g 12 -bf 2 -flags +mv4
# 8. video packets (resync markers) every ~150 bytes
enc resync.avi $M -t 0.8 $E -qscale:v 6 -g 12 -bf 0 -ps 150
# 9. intra pictures only, small quantiser (big DC and AC levels, escape codes)
enc intra_only.avi $T $E -qscale:v 2 -g 1 -bf 0 -flags +aic
# 10. adaptive quantiser (macroblock quantiser changes)
enc dquant.avi $M -t 1.0 $E -b:v 120k -g 12 -bf 2 -mbd rd -mpv_flags +qp_rd -lumi_mask 0.4 -dark_mask 0.4 -flags +aic
# 11. noisy source, big residuals, FMP4 tag
enc noisy_fmp4.avi $N -vf noise=alls=25:allf=t -vtag FMP4 $E -qscale:v 4 -g 6 -bf 2 -flags +qpel
# 12. Matroska
ffmpeg -v error -y $M -t 0.8 $E -qscale:v 6 -g 12 -bf 2 -f matroska bframes.mkv
for f in *.avi *.mkv *.m4v; do
  ffmpeg -v error -y -flags +bitexact -idct xvid -i "$f" -an -fps_mode passthrough -pix_fmt yuv420p -f framehash -hash sha256 - \
    | grep -v '^#' | awk -F', *' '{print $NF}' > "$f.framehash"
  ffprobe -v error -select_streams v:0 -show_entries stream=codec_tag_string,width,height,has_b_frames -of csv=p=0 "$f" > "$f.info"
done
ls -l *.avi *.mkv *.m4v *.framehash | awk '{print $5, $9}'
