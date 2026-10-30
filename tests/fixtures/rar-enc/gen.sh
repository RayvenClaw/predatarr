# Encrypted RAR test archives, made by RARLAB's own `rar` (the vendor's tool), checked by 7-Zip.
#
#   1. Fetch the two tarballs once (the only step that needs the network) and check their hashes:
#        wget https://www.rarlab.com/rar/rarlinux-x64-723.tar.gz   # RAR 5 (rar 7.23 cannot write RAR 4)
#        wget https://www.rarlab.com/rar/rarlinux-x64-624.tar.gz   # RAR 4 (rar 6.24, the last that can)
#        sha256sum rarlinux-x64-723.tar.gz rarlinux-x64-624.tar.gz
#          759b4b6aa0d9f77131882162951193f3a0e54bf60e1d8dc4255aa308accab588  rarlinux-x64-723.tar.gz
#          88e22a8e84125c947637bbf28c746e338a0a63279d80f9f9d7373603875db1eb  rarlinux-x64-624.tar.gz
#   2. Make the archives with no network, in a throwaway container (/dl holds the tarballs):
#        docker run --rm --network none -v "$PWD":/out:Z -v "$DL":/dl:ro,Z debian:12-slim sh /out/gen.sh
#   3. Check them with 7-Zip (an independent implementation): see README.md.
set -eu
export LC_ALL=C.UTF-8   # rar converts a non-ASCII password through the locale: make it UTF-8
cd /tmp
echo "759b4b6aa0d9f77131882162951193f3a0e54bf60e1d8dc4255aa308accab588  /dl/rarlinux-x64-723.tar.gz" | sha256sum -c
echo "88e22a8e84125c947637bbf28c746e338a0a63279d80f9f9d7373603875db1eb  /dl/rarlinux-x64-624.tar.gz" | sha256sum -c
mkdir r7 r6
tar xzf /dl/rarlinux-x64-723.tar.gz -C r7
tar xzf /dl/rarlinux-x64-624.tar.gz -C r6
RAR7=/tmp/r7/rar/rar
RAR6=/tmp/r6/rar/rar
mkdir w && cd w
cp /out/film.mkv /out/notes.txt .
A='correct-horse-1'
B='Pässwört-ß1'
rm -f /out/*.rar
mk() { rar=$1; out=$2; shift 2; $rar a -idq -ep "$@" /out/$out film.mkv notes.txt; }
# RAR 5: file data encrypted (-p), headers too (-hp); stored (-m0) and compressed (-m3).
mk $RAR7 rar5_p_m0.rar    -ma5 -m0 -p$A
mk $RAR7 rar5_p_m3.rar    -ma5 -m3 -p$A
mk $RAR7 rar5_hp_m0.rar   -ma5 -m0 -hp$B
mk $RAR7 rar5_hp_m3.rar   -ma5 -m3 -hp$B
# RAR 5 split over volumes (each part has its own IV), stored and compressed.
$RAR7 a -idq -ep -ma5 -m0 -v60k -p$A /out/rar5_split_m0 film.mkv notes.txt
$RAR7 a -idq -ep -ma5 -m3 -v60k -p$A /out/rar5_split_m3 film.mkv notes.txt
# RAR 3/4: file data (-p), headers too (-hp).
mk $RAR6 rar4_p_m0.rar    -ma4 -m0 -p$A
mk $RAR6 rar4_p_m3.rar    -ma4 -m3 -p$B
mk $RAR6 rar4_hp_m0.rar   -ma4 -m0 -hp$A
mk $RAR6 rar4_hp_m3.rar   -ma4 -m3 -hp$A
ls -l /out/*.rar
