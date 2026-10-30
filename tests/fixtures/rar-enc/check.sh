# Independent check of the archives: unrar (RARLAB's extractor, Debian's `unrar` 6.21, a different program
# from the `rar` that wrote them) extracts each with its password and the bytes must equal the
# originals (film.mkv, notes.txt); a wrong password must fail. (Alpine's 7zip is built without its RAR
# codec, so 7-Zip cannot be the oracle there.)
#   docker run --rm -v "$PWD":/f:ro,Z debian:12-slim sh -c \
#     'sed -i "s/Components: main/Components: main non-free/" /etc/apt/sources.list.d/debian.sources; \
#      apt-get update -qq; apt-get install -y -qq unrar >/dev/null; sh /f/check.sh'
# (the apt step needs the network; the checks do not)
set -u
export LC_ALL=C.UTF-8
cd /f
want_film=$(sha256sum film.mkv | cut -d' ' -f1); want_notes=$(sha256sum notes.txt | cut -d' ' -f1)
A='correct-horse-1'; B='Pässwört-ß1'
check() {
  f=$1; pw=$2; rm -rf /tmp/x; mkdir /tmp/x
  (cd /tmp/x && unrar x -y -inul -p"$pw" /f/$f) || { echo "FAIL extract $f"; return; }
  if [ "$(sha256sum /tmp/x/film.mkv | cut -d' ' -f1)" = "$want_film" ] && [ "$(sha256sum /tmp/x/notes.txt | cut -d' ' -f1)" = "$want_notes" ]; then echo "ok   $f"; else echo "FAIL bytes $f"; fi
  rm -rf /tmp/x; mkdir /tmp/x
  if (cd /tmp/x && unrar x -y -inul -p"wrong-password" /f/$f >/dev/null 2>&1); then echo "FAIL wrong password accepted $f"; fi
}
check rar5_p_m0.rar $A; check rar5_p_m3.rar $A; check rar5_hp_m0.rar "$B"; check rar5_hp_m3.rar "$B"
check rar5_split_m0.part1.rar $A; check rar5_split_m3.part1.rar $A
check rar4_split_m0.rar $A; check rar4_split_m3.rar $A
check rar4_p_m0.rar $A; check rar4_p_m3.rar "$B"; check rar4_hp_m0.rar $A; check rar4_hp_m3.rar $A
