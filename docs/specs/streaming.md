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

## 6. M1 in detail (written before the code)

### 6.1 NNTP client (`usenet::client`)

- `Connection<S>` is generic over `AsyncRead + AsyncWrite + Unpin`, so tests use in-memory streams
  and the mock server; `connect_tls` is the only constructor the application uses and it refuses
  anything but TLS with verification on (bundled Mozilla roots, plus an optional extra CA file per
  provider for private servers).
- Opening: read the greeting (`200`/`201`; `400` = service unavailable), then `AUTHINFO USER` and
  `AUTHINFO PASS` (`381` → `281`). A `481`/`482`/`502` is a credential error, which is not retried
  and trips the provider's circuit breaker at once.
- `bodies(ids)` pipelines up to `depth` `BODY` commands (1–4, per provider) and returns one result
  per id, in order. Per-article results: `Ok(raw body)`, `NotFound` (`430`), or a connection error.
  After a connection error or an unexpected status the connection is `broken` and every later id of
  that batch gets the error; the pool drops broken connections.
- Timeouts: connect 10 s, status line 15 s, body stall 15 s (time since the last byte, not a total).
  A body is capped at 4 MiB unstuffed.
- `stat(id)` and `date()` (keepalive) use the same machinery.

### 6.2 Providers, pool and scheduler

- A **provider** has: name, host, port (default 563), username, password, `max_connections`,
  `pipeline_depth`, `priority` (0 = primary, 1 = backup), `enabled`, optional extra CA (PEM).
- **Pool** per provider. Permits = `max_connections` (a semaphore, so the cap holds under any
  concurrency). Idle connections are reused (LIFO) and dropped after 60 s idle or when broken. The
  circuit breaker opens after 5 consecutive connection failures (immediately on a credential error)
  and stays open 30 s, growing to 5 min; then one probe connection is allowed (half-open).
- **Scheduler** `Fetcher::article(id, priority) -> Result<Bytes, ArticleError>`:
  1. cache hit → return;
  2. coalesce with an identical in-flight request;
  3. for each provider in priority order (primaries before backups): up to 3 attempts with 0.2 s /
     0.6 s backoff plus jitter on connection errors, each on a fresh connection; `430` skips to the
     next provider at once;
  4. decode yEnc; a CRC error counts as a failed attempt and moves to the next provider;
  5. every provider failed → `Missing` (the reader zero-fills and counts it).
  Priorities: `Blocking` > `Readahead` > `Background`. A waiting `Blocking` request takes the next
  free permit before any `Readahead` one. Dropping a request's future cancels it.
- **Hedging** (later in M1): a `Blocking` request that is slower than 2× the provider's p95 is
  repeated on another connection; the first answer wins.
- **Cache**: `Bytes` per message id, LRU, capped by total bytes (default 256 MiB). Entries are
  `Arc`-shared, never copied.

### 6.3 Mock NNTP server (`usenet::mock`, test support)

Serves articles from an in-memory store over any stream. Fault injection per message id and per
connection: `430`, close after N bytes, stall, corrupt a byte (CRC fails), answer with a wrong
code, fail authentication, count open connections and the peak (to prove the cap). The server is
the reference for client, pool and scheduler tests, and later for the end-to-end stream tests.

### 6.4 Provider settings

- Table `usenet_provider` (migration 0049 or the next free number):
  `id, name UNIQUE, host, port, username, password_enc BLOB, max_connections, pipeline_depth,
  priority, enabled, ca_pem, created_at, updated_at`. The password is sealed with the instance key
  (AAD `usenet_provider:<id>:password`) and is never returned by the API.
- API (admin only, session or API key like the other settings): `GET/POST /api/v1/usenet/providers`,
  `PATCH/DELETE /api/v1/usenet/providers/{id}`, `POST …/{id}/test` (connect, log in, `DATE`, fetch
  nothing; reports login time and round trip). `GET /api/v1/usenet/guide` returns the connection
  guide of §3 with the configured numbers.
- Validation: name 1–64 chars; host a DNS name or IP, no scheme or path; port 1–65535; username and
  password 1–256 printable characters; `max_connections` 1–100; `pipeline_depth` 1–4; the host must
  not resolve to loopback or link-local unless the existing private-address rule allows it.
- The global stream limits (`stream_max_total`, `stream_max_per_user`, cache size) are settings with
  the defaults of §2.4.
