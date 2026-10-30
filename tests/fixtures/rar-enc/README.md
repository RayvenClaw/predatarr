# Encrypted RAR fixtures

Real archives made by RARLAB's own `rar`, so the encryption is the vendor's, not ours:

| file | made with | what |
|---|---|---|
| `rar5_p_m0.rar` | rar 7.23 `-ma5 -m0 -p` | RAR 5, file data encrypted, stored |
| `rar5_p_m3.rar` | `-ma5 -m3 -p` | the same, compressed |
| `rar5_hp_m0.rar`, `rar5_hp_m3.rar` | `-ma5 -hp` (non-ASCII password) | headers encrypted too |
| `rar5_split_m0.part{1,2,3}.rar`, `rar5_split_m3.part{1,2}.rar` | `-ma5 -v60k -p` | split over volumes: the pieces of a file are one CBC stream cut at arbitrary bytes, all with the same IV |
| `rar4_p_m0.rar`, `rar4_p_m3.rar` | rar 6.24 `-ma4 -p` (m3: non-ASCII password) | RAR 3/4 (AES-128), file data encrypted |
| `rar4_hp_m0.rar`, `rar4_hp_m3.rar` | `-ma4 -hp` | RAR 3/4, headers encrypted too |

`film.mkv` (the Matroska fixture `../mkv/hevc_opus.mkv`) and `notes.txt` (400 text lines) are in every
archive. Passwords: `correct-horse-1` (ASCII) and `Pässwört-ß1` (UTF-8). RAR 5 archives use 2^15
iterations (WinRAR's default).

## Where the tools come from

`rar` 7.23 can no longer write RAR 4, so two tarballs are used. Both are RARLAB's trial binaries,
fetched once from `https://www.rarlab.com/rar/` and checked against these hashes by `gen.sh` before they
run (with `--network none`):

```
759b4b6aa0d9f77131882162951193f3a0e54bf60e1d8dc4255aa308accab588  rarlinux-x64-723.tar.gz
88e22a8e84125c947637bbf28c746e338a0a63279d80f9f9d7373603875db1eb  rarlinux-x64-624.tar.gz
```

## The independent check

`check.sh` extracts every archive with Debian's `unrar` 6.21 (a different program from `rar`) and compares
the bytes to the originals; a wrong password must fail. All ten sets passed. Alpine's `7zip` package is
built without the RAR codec, so 7-Zip could not be the oracle. `rar` and `unrar` come from the same
vendor; what is independent of *our* code is that the plaintext they reproduce is the original file.

Non-ASCII passwords: `rar` converts the password through the locale, so `gen.sh` and `check.sh` run with
`LC_ALL=C.UTF-8` (the first run without it made an archive `unrar` itself could not open).
