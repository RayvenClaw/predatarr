# Two more archives, added after the first set so that one stays as it was: RAR 3/4 split over volumes
# (rar 6.24, which names the volumes .rar, .r00, .r01), stored and compressed. Same tarballs and hashes as gen.sh:
#   docker run --rm --network none -v "$PWD":/out:Z -v "$DL":/dl:ro,Z debian:12-slim sh /out/gen_rar4_split.sh
set -eu
export LC_ALL=C.UTF-8
cd /tmp
echo "88e22a8e84125c947637bbf28c746e338a0a63279d80f9f9d7373603875db1eb  /dl/rarlinux-x64-624.tar.gz" | sha256sum -c
mkdir r6 && tar xzf /dl/rarlinux-x64-624.tar.gz -C r6
mkdir w && cd w && cp /out/film.mkv /out/notes.txt .
rm -f /out/rar4_split_*
/tmp/r6/rar/rar a -idq -ep -ma4 -m0 -v60k -pcorrect-horse-1 /out/rar4_split_m0 film.mkv notes.txt
/tmp/r6/rar/rar a -idq -ep -ma4 -m3 -v60k -pcorrect-horse-1 /out/rar4_split_m3 film.mkv notes.txt
ls -l /out/rar4_split_*
