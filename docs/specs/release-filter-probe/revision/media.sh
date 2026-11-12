# The library of probe.sh: one movie and one episode file, each a real 1080p PROPER (the *arr reads
# the resolution from the video, so a smaller picture would not be Bluray-1080p).
set -eu
mk() { mkdir -p "$(dirname "$1")"; ffmpeg -loglevel error -y -f lavfi -i "testsrc=size=1920x1080:rate=10:duration=1" -f lavfi -t 1 -i "anullsrc=r=8000:cl=mono" -map 0:v -map 1:a -metadata:s:a:0 language=eng -c:v libx264 -preset ultrafast -crf 45 -c:a aac "$1"; echo "made $1"; }
mk "/media/movies/The Matrix (1999)/The.Matrix.1999.PROPER.1080p.BluRay.x264-OLD.mkv"
mk "/media/tv/Breaking Bad/Season 01/Breaking.Bad.S01E01.PROPER.1080p.BluRay.x264-OLD.mkv"
chmod -R a+rwX /media
