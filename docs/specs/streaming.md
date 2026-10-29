# Native NZB streaming

Status: built section by section; each section says what is done. Off until a Usenet provider is saved.

A release picked in the manual search plays in the browser while its articles still arrive from
Usenet. Everything is native Rust: NNTP, yEnc, archive offset mapping, the segment cache and the
remuxer. There is no ffmpeg. **Video is never transcoded**: H.264, HEVC and AV1 packets are copied
unchanged into fragmented MP4 for HLS.

## 1. Decisions

| Topic | Decision |
|---|---|
| Who may stream | Admins only (the existing admin check). No new permission. |
| Video | Copy only. The browser decides what it can decode; the player checks the codec string with `MediaCapabilities` before playing and says so when it can't. |
| Audio | Copy when the browser can play it (AAC, Opus, FLAC, MP3; AC3/E-AC3 on Edge and Safari). v1.1 adds pure-Rust AC3, E-AC3 and DTS-core decoders with FLAC output. TrueHD (no public spec) is refused when it is the only track. |
| Subtitles | Text only (SRT, ASS) as WebVTT. Image subtitles are out of scope (they would need burning in). |
| Providers | A setting in predatarr: host, TLS port, user, password (write-only, encrypted at rest), connections predatarr may use, priority (primary or backup). The settings page shows a guide for how many connections a number of streams needs. |
| Dependencies | No new heavy crates. NNTP, yEnc, NZB, RAR, EBML and MP4 are written in-house. |
| Failure policy | An article is retried, hedged, tried on a backup provider, then zero-filled and reported. Missing container headers or keyframe index fail before playback starts, never during it. PAR2 repair during playback is impossible (needs the whole release). |

Out of scope: compressed or encrypted archives, 7z, AVI/TS sources, MKV without Cues, image
subtitles, video transcoding, TrueHD decoding.

## 2. Architecture

```
Search ──Play──▶ POST /api/v1/stream ──▶ Session
                                          │ NZB (existing grab path, counts the grab budget)
                                          ▼
   src/usenet  nzb · nntp · pool · yenc · fetch (priority, retries, hedging) · cache (LRU)
                                          ▼
   src/vfs     layout (yEnc offsets) · detect (magic, PAR2 names) · rar · split · reader
                                          ▼
   src/remux   index (MKV Cues / MP4 stss) · playlist (HLS VOD) · fmp4 writer · audio
                                          ▼
   /api/v1/stream/{id}/master.m3u8 · init.mp4 · seg/{n}.m4s · subs/{n}.vtt
                                          ▼
   web: pages/watch (hls.js, own controls)
```

### 2.1 `src/usenet`

- `nzb`: quick-xml, no DTD or entities. Limits: NZB ≤ 32 MiB, ≤ 10 000 files, ≤ 500 000 segments,
  message ids ≤ 250 bytes and printable ASCII without `<`, `>` or space (nothing can end an NNTP
  command). Duplicate or zero segment numbers are refused; a gap is allowed (an article that was
  never posted) and reported, and the health check decides whether it matters.
- `yenc`: pure decoder (`=ybegin`, `=ypart`, `=yend`, escapes, CRC32 per part). A bad CRC counts as
  a missing article. Target above 1 GB/s on one core.
- `nntp`: pure response parser and command writer, then an async client over TLS only (port 563,
  certificate verification on; plain 119 is rejected). `AUTHINFO`, `BODY`, `STAT`, `DATE`.
  Responses are capped at 4 MiB. Pipelining of 2–4 `BODY` commands per connection.
- `pool`: per-provider pool with a connection cap, idle reaping, circuit breaker with half-open
  probing, and adaptive concurrency from measured throughput and latency.
- `fetch`: scheduler with three priorities (blocking, readahead, metadata). Seeks cancel stale
  readahead. A request slower than twice the p95 latency is hedged on a second connection.
  Transient errors get three attempts with backoff and jitter on a fresh connection. `430` goes to
  the next provider.
- `cache`: decoded segments as reference-counted `Bytes` in an LRU capped by bytes; optional disk
  tier under the data directory, deleted with the session; drops to memory only on ENOSPC.

### 2.2 `src/vfs`

- `layout`: the first article of every file gives the decoded size and part size (`=ybegin size`,
  `=ypart`); part n starts at (n−1) × part size. Every fetched article is checked against it, with
  binary search as the fallback.
- `detect`: files are identified by magic bytes (RAR4/5, EBML, `ftyp`, PAR2). The PAR2 index maps
  real names to the MD5 of each file's first 16 KiB, which undoes obfuscated names.
- `rar`: RAR4 and RAR5 headers of multi-volume archives stored without compression. Compressed,
  encrypted, header-encrypted and solid archives are refused with a reason. Checked arithmetic.
- `split`: `.001`, `.002`, … joined in order.
- `reader`: `read_at(offset, buf)` over the inner media file, detecting sequential reads to drive
  readahead.
- Health check before playback: `STAT` on the first and last article of every file plus about 2 %
  of the rest, and a throughput probe against the release bitrate.

### 2.3 `src/remux`

- `index`: MKV `SeekHead`, `Info`, `Tracks`, `Cues`; MP4 `moov` with `stss` and `stts`. Yields
  keyframe times, the codec private data and the exact codec string (`avcC`, `hvcC`, `av1C`).
- `playlist`: a complete HLS VOD playlist from the start; segment boundaries are keyframes merged
  to at least 4 s, so the whole timeline is seekable at once.
- `fmp4`: writes `ftyp`/`moov` init and one `moof`/`mdat` per segment from the source clusters.
  Each segment is produced independently from a byte range, so a seek needs no restart and the
  result is cacheable.
- Dolby Vision profile 7 is out of scope in v1.

### 2.4 HTTP

| Endpoint | Purpose |
|---|---|
| `POST /api/v1/stream` | Fetch the NZB through `grab()` (request log source `stream`) and start preparing. Idempotent per user and release. |
| `GET /api/v1/stream/{id}` | State, progress, completeness, tracks, codec strings, playability. |
| `GET …/master.m3u8`, `video.m3u8`, `init.mp4`, `seg/{n}.m4s`, `subs/{n}.vtt` | HLS. Session cookie auth so `<video>` and hls.js work. |
| `DELETE /api/v1/stream/{id}` | Stop. |
| `GET/PUT /api/v1/usenet/providers` | Provider settings; the password is write-only. |
| `GET /api/v1/ai/streams` | Read-only diagnostics for debugging a running install. |

Session ids are 128-bit random values; a session is visible to the user who started it. Limits:
one stream per user, three in total (settings).

## 3. Connection guide (shown on the providers page)

connections ≈ ⌈1.5 × release bitrate ÷ measured throughput per connection⌉ + 2 (hedging).
Rough sizes: 1080p WEB-DL (8–15 Mbit/s) 3–6; 1080p remux (25–40) 6–12; 4K remux (60–80) 15–25.
The provider's total limit must cover predatarr **and** SABnzbd, which share the account.

## 4. Verification

- Parsers are pure functions over byte slices (nzb, yenc, nntp responses, rar, ebml, mp4, fmp4),
  with `#![forbid(unsafe_code)]`, no `unwrap`/`expect`/indexing in them, checked `u64` arithmetic.
- Unit and property tests (`proptest`): yEnc round trip, offset map covers every byte once, random
  `read_at` equals the reference file, playlist durations add up.
- A mock NNTP server with fault injection (430, drops, slow, bad CRC) for retry, hedging, failover
  and zero-fill tests; deterministic simulation of the scheduler with paused tokio time.
- Differential tests against independent tools in throwaway containers (`unrar`, `ffprobe`,
  `mkvinfo`, a reference yEnc encoder). PAR2 slice checksums verify every byte the VFS returns.
- Fuzz targets for every parser; `cargo-mutants` on parsers and scheduler; coverage ≥ 90 % in the
  three modules.
- Browser end-to-end with Playwright on the AV1/Opus fixture (Playwright's Chromium has no
  proprietary codecs), plus chaos runs (dropped connections, 430s, session kill).

## 5. Milestones

| # | Scope |
|---|---|
| M0 | Codec and remux spike: fMP4 from MKV in hls.js on Chrome, Edge, Safari; support matrix |
| M1 | Usenet core: yEnc, NZB, NNTP, pool, scheduler, cache, mock server, providers setting and UI |
| M2 | VFS: detection, PAR2 names, offset map, RAR, split, reader, health check |
| M3 | Remux: indexes, playlists, fMP4 writer, audio and subtitle tracks, session lifecycle |
| M4 | Player: Play button, watch page, controls, codec check, progress, errors |
| M5 | Hardening: fuzz, resource limits, security review, e2e, rollout behind a feature flag |
| v1.1 | Pure-Rust AC3, E-AC3, DTS-core decoders with FLAC output |
