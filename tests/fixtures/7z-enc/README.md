# Encrypted 7z fixtures

Made by `gen.sh` with 7-Zip 24.09 (`7zz`, the reference implementation) in a throwaway `alpine:3.22`
container; `*.slt` is `7zz l -slt -p<password>` of each archive (names, sizes), the oracle the tests compare
the listing against. The inputs are `../7z/in/*` and `../mkv/h264_aac_ac3_srt.mkv` (as `Film.mkv`); the tests
compare every extracted file byte for byte with them.

Passwords (test data only): `P1 = "s3cret-ü"` (non-ASCII on purpose: the key is derived from the UTF-16LE
form of the password) and `P2 = "second"`.

| archive | what it holds | encrypted header |
|---|---|---|
| `copy_aes` | a.txt, b.bin, nfo.txt stored (Copy + AES) | no |
| `lzma2_aes` | a.txt, c.bin, LZMA2 + AES | no |
| `solid_aes` | one solid LZMA2 block, 3 files | no |
| `bcj_aes` | BCJ + LZMA2 + AES | no |
| `delta_aes` | Delta + LZMA2 + AES | no |
| `hdr_copy_aes` | stored files | yes (`-mhe=on`, P1) |
| `hdr_lzma2_aes` | LZMA2 files | yes (P2) |
| `hdr_only` | one tiny file, the smallest archive with an encrypted header | yes (P1) |
| `film_copy_aes`, `film_lzma2_aes`, `film_hdr_aes` | the Matroska fixture as `Film.mkv` (P1, P1, P2) | the last |
| `film_copy_split.7z.001-.005` | `Film.mkv` stored in five 40 kB volumes | no |

7-Zip writes the key derivation at 2^19 rounds, no salt and a random 16-byte IV. The round limit and the
plain-key form (exponent 0x3F) are tested with crafted properties instead (7-Zip does not write them).
