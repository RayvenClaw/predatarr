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
| Audio | Copy when the browser can play it (AAC, Opus, FLAC, MP3; AC3/E-AC3 on Edge and Safari). AC-3 elsewhere is converted to FLAC on the server (§21); v1.1 also plans E-AC3 and DTS-core decoders. TrueHD (no public spec) is refused when it is the only track. |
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

- `nzb`: quick-xml, no entities. The standard NZB header `<!DOCTYPE nzb PUBLIC "-//newzBin//DTD NZB 1.1//EN" "http://www.newzbin.com/DTD/nzb/nzb-1.1.dtd">` is accepted and the DTD is never fetched (every real indexer sends it); a DOCTYPE with an internal subset (`[ … ]`, the only form that can declare entities) is refused. Limits: NZB ≤ 32 MiB, ≤ 10 000 files, ≤ 500 000 segments,
  message ids ≤ 250 bytes and printable ASCII without `<`, `>` or space (nothing can end an NNTP
  command). Duplicate or zero segment numbers are refused; a gap is allowed (an article that was
  never posted) and reported, and the health check decides whether it matters.
- `yenc`: pure decoder (`=ybegin`, `=ypart`, `=yend`, escapes, CRC32 per part). A bad CRC counts as
  a missing article. Target above 1 GB/s on one core.
- `nntp`: pure response parser and command writer, then an async client over TLS only (port 563,
  certificate verification on; plain 119 is rejected). `AUTHINFO`, `BODY`, `STAT`, `DATE`.
  Article bodies are capped at 20 MiB (above the NZB and yEnc limit of 16 MiB per article).
  Pipelining of 2–4 `BODY` commands per connection.
- `pool`: per-provider pool with a connection cap, idle reaping, circuit breaker with half-open
  probing, and adaptive concurrency from measured throughput and latency.
- `fetch`: scheduler with three priorities (blocking, readahead, metadata). Seeks cancel stale
  readahead. A request that takes far longer than usual is hedged on a second connection (§45).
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
- `rar`: RAR4 and RAR5 headers of multi-volume archives. Stored members are read in place;
  compressed ones are unpacked on the fly (`rarlz`, `rarppm`, §15.6). Encrypted,
  header-encrypted and solid archives are refused with a reason. Checked arithmetic.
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
| `POST /api/v1/stream` | Fetch the NZB through `grab()` (logged as a manual download: the request log's `source` is a closed list owned by the indexer proxy, and a stream is a manual action) and start preparing. Idempotent per user and release. |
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
| v1.1 | Pure-Rust AC3 (done, §21), E-AC3, DTS-core decoders with FLAC output |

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
  A body is capped at 20 MiB unstuffed. A larger one is read to its end and dropped (`TooLarge`,
  counted as a missing article); the connection stays usable and the provider is not blamed. Only a
  body running past twice the cap breaks the connection. Posters do use ~4.3 MB articles: an
  earlier 4 MiB cap broke every connection on them and paused the provider.
- `stat(id)` and `date()` (keepalive) use the same machinery.

### 6.2 Providers, pool and scheduler

- A **provider** has: name, host, port (default 563), username, password, `max_connections`,
  `pipeline_depth`, `priority` (0 = primary, 1 = backup), `enabled`, optional extra CA (PEM).
- **Pool** per provider. Permits = `max_connections` (a semaphore, so the cap holds under any
  concurrency). Idle connections are reused (LIFO) and dropped after 60 s idle or when broken.
- **Three kinds of trouble, three answers** (one breaker pause used to refuse every read, so each
  stream started during it failed at once):
  - *A connection breaks or cannot be made* (reset, timeout, refused): the **circuit breaker**
    opens after 5 in a row, for 5 s, doubling to 2 min; then one probe connection is allowed
    (half-open). Failures that arrive while it is open change nothing (11 broken connections used to
    double a 30 s pause to 5 min), and neither does a request that was already running closing it:
    only the probe does.
  - *The server says "try later"* (`400`, `502`, `503`: a connection or rate limit, a restart;
    `502` is how providers say "too many connections", so it is not read as a wrong password): the
    pool puts **dialing on hold** for 2 s, doubling with each one in a row up to 2 min, and goes back
    to 2 s after a request goes through. Idle connections keep being used, the breaker stays
    closed, and no new connection is attempted during the hold.
  - *The login is refused* (`481`, `482`): the breaker opens at once for 60 s, doubling to 2 min.
    Nothing waits for it.
  Every pause is logged once at `warn` with the provider's name and the reason (`usenet provider
  paused …`, `… answered try later …`), and the latest cause stays in the pool snapshot
  (`last_error`, `throttled`, `dial_hold_retry_in_ms`).
- **Scheduler** `Fetcher::article(id, priority) -> Result<Bytes, ArticleError>`:
  1. cache hit → return;
  2. coalesce with an identical in-flight request;
  3. for each provider in priority order (primaries before backups): up to 4 tries with 0.25 s /
     0.5 s / 1 s backoff plus jitter on connection errors, each on a fresh connection; `430` skips
     to the next provider at once. When the pool says it is paused (breaker open, dialing on hold)
     it also says for how long, and a `Blocking` read **waits that out** and asks again, up to 20 s
     in all per provider (`FetchConfig::wait`). Waiting costs no try, so a limit that lasts a few
     answers never turns into a failure; a `Readahead` prefetch does not wait (the read that needs
     the article will), and a health check (`stat`) does not either. A pause longer than the
     remaining budget, or a refused login, ends the provider at once;
  4. decode yEnc; a CRC error counts as a failed attempt and moves to the next provider;
  5. no provider has it → `Missing` (the reader zero-fills and counts it); some provider could not
     be asked and none had it → `Unavailable` (zero-filled and counted apart, and when it keeps a
     whole release from opening the failure is `usenet_unavailable`: "try again in a minute", never
     "incomplete").
  Priorities: `Blocking` > `Readahead` > `Background`. A waiting `Blocking` request takes the next
  free permit before any `Readahead` one. Dropping a request's future cancels it.
- **One download per article** (2026-12-22, §45): a `Blocking` read that needs an article a prefetch is
  on moves that prefetch up instead of starting a second download. A read that is given up (a seek)
  leaves the queue; an article that is already arriving goes on into the cache, because stopping it
  costs the connection.
- **Hedging** (2026-12-22, §45): a `Blocking` request that is slower than 4× the usual time is
  repeated on another connection; the first answer wins.
- **Cache**: `Bytes` per message id, LRU, capped by total bytes (default 1 GiB). Entries are
  `Arc`-shared, never copied.

### 6.3 Mock NNTP server (`usenet::mock`, test support)

Serves articles from an in-memory store over any stream. Fault injection per message id and per
connection: `430`, close after N bytes, stall, corrupt a byte (CRC fails), answer with a wrong
code, fail authentication, count open connections and the peak (to prove the cap). The server is
the reference for client, pool and scheduler tests, and later for the end-to-end stream tests.

### 6.4 Provider settings

- Table `usenet_provider` (migration 0050):
  `id, name UNIQUE, host, port, username, password_enc BLOB, max_connections, pipeline_depth,
  priority, enabled, ca_pem, created_at, updated_at`. The password is sealed with the instance key
  (AAD `usenet_provider:<id>:password`) and is never returned by the API.
- API (admin only, session or API key like the other settings): `GET/POST /api/v1/usenet/providers`,
  `PATCH/DELETE /api/v1/usenet/providers/{id}`, `POST …/{id}/test` (connect, log in, `DATE`, fetch
  nothing; reports login time and round trip). `GET /api/v1/usenet/guide` returns the connection
  guide of §3 with the configured numbers.
- Shapes. A provider is `{id, name, host, port, username, has_password, max_connections,
  pipeline_depth, priority (0 primary, 1 backup), enabled, has_ca, created_at, updated_at}`; the
  password and the CA text are accepted on write only (`password`, `ca_pem`; on PATCH an absent
  `password` keeps the stored one and `ca_pem: null` removes the CA). Names are unique (409
  `name_taken`). `POST …/test` answers `{ok, login_ms, round_trip_ms, message}`: errors are
  mapped to a short generic message (could not connect, certificate not trusted, login refused,
  no answer), the detail goes to the log, never the password. `GET /guide` answers
  `{providers: [{id,name,priority,max_connections}] (enabled ones), total_connections (enabled
  primaries), backup_connections, mbps_per_connection, tiers: [{name, mbit_min, mbit_max,
  connections_min, connections_max, streams}], warning}`; `mbps` is an optional query parameter
  (0.1–50 MB/s, default 0.75, a typical single-connection rate; the Test button reports a real
  one later), connections per tier are `ceil(1.5 × Mbit/s ÷ (mbps × 8)) + 2` at the tier's low and
  high bit rate, and `streams` is `floor(total_connections / connections_max)`. Changing the host,
  port or user name of a provider needs the password again (400 `password_required`), so a stored
  password never follows the account to another server.
- Validation: name 1–64 chars; host a DNS name or IP, no scheme or path; port 1–65535; username and
  password 1–256 printable characters; `max_connections` 1–100; `pipeline_depth` 1–4; `ca_pem` is
  optional PEM of at most 64 KiB that must parse as certificates. The host may be a local address:
  the settings are admin-only and a private server (or a test one) is a legitimate use.
- The global stream limits (`stream_max_total`, `stream_max_per_user`, cache size) are settings with
  the defaults of §2.4.

## 7. M2 in detail (written before the code)

### 7.1 One random-access abstraction

Everything between an article and the video demuxer is a `ReadAt`:

```rust
trait ReadAt: Send + Sync {
    fn len(&self) -> u64;
    // Fills `buf` from `off`; returns min(buf.len(), len - off). 0 at or past the end.
    fn read_at<'a>(&'a self, off: u64, buf: &'a mut [u8]) -> BoxFuture<'a, Result<usize, ReadError>>;
}
```

Contract: a read is **complete or an error**. Data that cannot be had (an article missing on every
provider) is zero-filled and counted in `Gaps`; it is not an error, because playback should glitch,
not stop. Only structural failures are errors (`Corrupt`: an article does not fit the layout;
`Io`).

Three implementations cover every source layout:

1. `ArticleFile`: one posted file, `FileLayout` + `Fetcher`.
2. `Composite`: a list of extents `(source, start_in_source, len)`. A **split file** (`.001`,
   `.002`) is whole sources in order; a **RAR inner file** is slices of the volumes' data areas.
   `Slice` is the one-extent case.
3. In-memory bytes, for tests and already-fetched headers.

### 7.2 `FileLayout`

Built from the NZB file's segments and one probe (the first article: `=ybegin size`, `=ypart`
gives the part size). Part `n` covers `[(n-1)·P, min(n·P, size))`. `plan(off, len)` returns the
spans a read needs: `(segment id | gap, offset in part, length, offset in buffer)`. A segment
number the NZB lacks is a gap. Every article actually fetched is checked against the formula
(`begin`, `data.len()`); a mismatch is `Corrupt`, not silently trusted.

Readahead: after a read ending in part `k`, parts `k+1..k+W` are fetched at `Readahead` priority
(W from the stream's bitrate, default 8). A seek cancels prefetches outside the new window.

### 7.3 RAR

Only what streaming needs: headers of RAR 4.x and 5.x volumes. Stored (method 0) members are
played in place; compressed members are unpacked (§15.6).

- RAR5: signature `52 61 72 21 1A 07 01 00`; blocks `CRC32(4) size(vint) type(vint) flags(vint)
  [extra size] [data size] …`; file header gives name, unpacked size, compression info (method),
  `split_before`/`split_after`, data CRC. End-of-archive header has "next volume" flag.
- RAR4: signature `52 61 72 21 1A 07 00`; headers `crc(2) type(1) flags(2) size(2)`, file header
  `0x74` with pack/unpack size (+ high 32 bits with the LARGE flag), method `0x30` = stored.
- Refused with a reason: encrypted data or headers, solid archives, a file
  that does not continue in the next volume as the flags say, a size that overflows or exceeds
  its volume. Each header length is checked against the bytes actually available.
- Output: for the first media file found (largest by size), a `Composite` of extents, one per
  volume that holds a piece of it. Volumes are ordered by their part number (`.partNN.rar` / `.rNN`).

### 7.4 Finding the media file

`detect` looks at the first bytes of each NZB file, not at its name (names are often
obfuscated): RAR4/5, EBML (`1A 45 DF A3`, MKV/WebM), `ftyp` at offset 4 (MP4), PAR2 (`PAR2\0PKT`),
else "other". Sets: plain media file; RAR volumes (ordered by volume number from the headers,
not the names); split files (names as the fallback order). PAR2 packets (file description) give
real file names, and the 16 KiB hash of each file, so obfuscated posts can be matched and ordered.

### 7.5 Health check

Before playback: `STAT` the first and last article of every selected file and a sample of ≈2 % of
the rest (at least 8, at most 200 per file), then a throughput probe (fetch 4 consecutive
articles from the middle). The result is `ok`, `degraded` (gaps present, listing how many) or
`failed` (a critical piece missing: first/last article of a media volume, or the share of missing
sampled articles over 10 %), plus the measured MB/s, which the UI compares to the bitrate.

**Two steps (2026-11-30).** For a release played for the first time the check took longer than
everything else before the first picture, opening the index included, so such a release is only
looked at before it starts: `first_look` asks about both
ends of every media file and a spread of 16 articles, all at once, and fails what is plainly gone
(an end missing, or over a tenth of those asked). The stream is ready at once. The full sample and
the speed test (`check_with`) then run beside it and replace the health when done. What they find
can only lower it: a release over the 10 % limit is shown as `degraded` with the reason "found after
the stream had begun", because it is already playing and gaps are handled where they are read. Until
the speed is measured `mbps` is 0 (no speed shown, no slow warning). A remembered start is
unchanged (§ nzb-library "A faster start"), and its speed is the stored one.

### 7.6 Release assembly (`vfs::release`, `vfs::detect`)

Input: an `Nzb` and a `Fetcher`. Output: one `ReadAt` over the media file plus what is known about
it, or a reason it cannot be played.

1. **Probe** the lowest-numbered listed segment of every file, in parallel (bounded to the pool).
   The decoded article gives the file size (`=ybegin size`), the real name, the part number and the
   part size (the article's own length, when it is not the last part; otherwise another segment is
   probed). Its first bytes are kept for step 2. A file whose probe fails everywhere is dropped and
   reported.
2. **Sniff** the first bytes (`detect::sniff`): RAR4/5, EBML, MP4 (`ftyp`), PAR2, 7z, ZIP, AVI, else
   other. PAR2 and "other" files are ignored; 7z, ZIP and AVI are named in the refusal if nothing
   playable is left.
3. **Plain media**: the largest EBML/MP4 file wins; its `ArticleFile` is the result.
4. **RAR volumes**: ordered by the volume rank in the name (`.part01.rar`, `.rar` then `.r00`,
   `.r01`…), then by the volume number RAR5 records, then NZB order. Each volume's headers are read
   through its `ArticleFile`: the first volume alone (it settles the password), the others 32 at once,
   and none further than a file that goes on in the next volume (§45); `assemble` chains the pieces; the largest inner file that sniffs as
   EBML/MP4 wins and becomes a `Composite` over the volumes.
5. **Split files** (`.001`, `.002`…, first piece sniffs as media): `Composite::concat`.
6. **ZIP files** (§40.1): the entries of a posted ZIP; a stored one is a window on the file, a deflated one is decoded in order.

Deferred: matching obfuscated RAR4 volumes to their order through PAR2 file descriptions (needs an
MD5 of each file's first 16 KiB). RAR5 carries its volume numbers, and the common RAR4 posts keep
their names or their NZB order, so these cases are the exception.

Errors name the reason shown to the user: `NoMedia` (lists what was found), `Unsupported`
(encrypted/solid RAR, an encrypted ZIP, AVI), `Incomplete` (a RAR volume or the start of a file is
missing), `Corrupt`.

## 8. M3 in detail (written before the code): the remuxer

Input: a `ReadAt` over a Matroska/WebM file (MP4 sources come later). Output: an HLS VOD playlist,
an init segment and media segments in fragmented MP4, produced independently per segment.

### 8.1 Matroska reading (`remux::ebml`, `remux::mkv`)

- EBML elements: id (1–4 bytes, marker kept), size (1–8 bytes, marker removed; all ones = unknown).
  Every size is checked against the parent and the file; nesting ≤ 8 deep; master elements are
  walked, never recursed unbounded.
- Read at open: `EBML` header (DocType `matroska` or `webm`), `Segment` position, `SeekHead` (to find
  `Info`, `Tracks`, `Cues`), `Info` (TimecodeScale, Duration), `Tracks`, `Cues`. All come from a few
  small reads; `Cues` is usually at the end, so it is read through its SeekHead position.
- Tracks: number, type, codec id, codec private, language, name, default/forced flags, default
  duration; video: pixel size, colour (primaries, transfer, range, max CLL/FALL); audio: sampling
  frequency, channels, bit depth. **Content encoding**: header stripping (algo 3) is supported (the
  stripped bytes are put back in front of every frame); any other compression or encryption makes
  the track unsupported.
- No `Cues` ⇒ refused ("not seekable"): scanning clusters for a keyframe index would read the whole
  file.
- Blocks: `SimpleBlock` and `BlockGroup/Block`, track number vint, int16 timecode relative to the
  cluster, flags (keyframe, lacing). Xiph, EBML and fixed-size lacing are supported; every laced
  frame is a sample.

### 8.2 Segments

- Video keyframes come from the Cues of the first video track: `(time, cluster position)`. Cue
  points are merged into segments of at least 4 s (target 6 s): a segment starts at a cue time.
- Segment `i` holds every block with `t_i ≤ time < t_{i+1}` of the chosen video track and the chosen
  audio track (and text tracks). Bytes read: from the cluster of `t_i` up to the cluster of
  `t_{i+1}`, and of that one the start, until its keyframe and sound half a second past the boundary
  were seen (§45); parsed block by block; blocks outside the interval are skipped.
- **Gaps.** A cluster damaged after its timecode gives the frames before the damage. When the gap
  took the start of a cluster (its header or timecode), the next Cluster header is looked for, and
  past 16 MiB without one the Cues say where the next segment starts. A segment whose own keyframe is
  in the gap starts at its next keyframe; without another it is served without video (without any
  sample when there is no sound either), and hls.js steps over the hole. It must not fail: the player
  asks for a failed segment again and again and never gets past it. The segment before a gap ends at
  the first frame at or after `t_{i+1}` when that keyframe is lost.
- A segment is a pure function of the file and `(i, audio track)`, so any segment can be produced
  on demand, in any order, and cached.

### 8.3 Timing (the part that goes wrong in other remuxers)

Matroska stores presentation times in decode order; fragmented MP4 needs decode times.

- Per fragment, the video samples' times sorted ascending are `q_0 ≤ q_1 ≤ …`. The decode time of
  the sample at decode position `k` is `DTS_k = q_k − shift`, and the composition offset is
  `PTS_k − DTS_k` (signed, `trun` version 1).
- `shift` is **one constant per track**, computed once while the stream is prepared, from the
  first segment: `max_k(q_k − p_k)` where `p_k` are the times in decode order (0 for streams
  without B-frames). Because the first sample of a closed GOP has the smallest time, the first DTS
  of the next fragment equals the last DTS plus its duration, so the timeline has no gap or overlap
  at fragment borders. A later fragment that needs a larger shift gets negative offsets (legal).
- The last sample of a fragment ends exactly at the next fragment's first DTS (`t_{i+1} − shift`).
- Timescales: video 90 000, audio = its sampling rate. Times are converted from the Matroska scale
  once per sample from the absolute value (no accumulation), so segments stay aligned.

### 8.4 Sample entries and codec strings

| Matroska codec | Sample entry | Config | MSE codec string |
|---|---|---|---|
| `V_MPEG4/ISO/AVC` | `avc1` | `avcC` = CodecPrivate | `avc1.PPCCLL` from avcC |
| `V_MPEGH/ISO/HEVC` | `hvc1` | `hvcC` = CodecPrivate | `hvc1.P.C.Lxx.B0` from hvcC |
| `V_AV1` | `av01` | `av1C` = CodecPrivate | `av01.P.LLT.DD` from av1C |
| `A_AAC` | `mp4a` | `esds` from AudioSpecificConfig | `mp4a.40.2` (from the config) |
| `A_OPUS` | `Opus` | `dOps` from OpusHead | `opus` |
| `A_FLAC` | `fLaC` | `dfLa` from CodecPrivate | `flac` |
| `A_AC3` / `A_EAC3` | `ac-3` / `ec-3` | `dac3` / `dec3` from the first frame | `ac-3` / `ec-3` |
| `A_MPEG/L3` | `mp4a` | `esds` objectType 0x6B | `mp4a.6B` |

Others (VP9 without a usable private, DTS, TrueHD, PGS…) are listed as unsupported tracks and never
selected. HDR is signalled through `colr` (nclx) and, for HEVC/AV1, the config boxes; Dolby Vision
profile 7 is out of scope.

### 8.5 Playlists and the player contract

- `GET …/index.m3u8?audio=N` — VOD playlist, `EXT-X-VERSION:7`, `EXT-X-MAP` → `init.mp4?audio=N`,
  one `EXTINF` per segment (exact durations), `EXT-X-ENDLIST`. The master playlist carries
  `CODECS`, `RESOLUTION`, `BANDWIDTH` (from the file size and duration), `VIDEO-RANGE`.
- Segments are muxed (video + the chosen audio in one `moof`/`mdat` pair per track). Switching
  audio loads the playlist for the other track.
- Text subtitles (SRT, ASS, WebVTT in Matroska) are converted to WebVTT, one file per track and
  video segment, referenced as `EXT-X-MEDIA TYPE=SUBTITLES`.

### 8.6 Order of work

`ebml` → `mkv` index (tracks, cues) → block reader with lacing → fMP4 boxes (`ftyp`/`moov`,
`moof`/`mdat`) → codec configs → segment builder with the timing rules → playlists → real files
(ffmpeg-generated H.264/HEVC/AV1 fixtures, checked by ffprobe in a throwaway container).

## 9. Playlists, sessions and HTTP (written before the code)

### 9.1 Playlists (`remux::playlist`, pure)

- Media playlist for audio choice `a`: `#EXTM3U`, `#EXT-X-VERSION:7`, `#EXT-X-TARGETDURATION` (ceil
  of the longest segment), `#EXT-X-MEDIA-SEQUENCE:0`, `#EXT-X-PLAYLIST-TYPE:VOD`,
  `#EXT-X-INDEPENDENT-SEGMENTS`, `#EXT-X-MAP:URI="init.mp4?audio=a"`, one `#EXTINF:<s.mmm>,` +
  `seg/<n>.m4s?audio=a` per segment, `#EXT-X-ENDLIST`. Durations are exact (from the Cues).
- Master playlist: one `#EXT-X-STREAM-INF` with `BANDWIDTH` (file bytes × 8 / duration),
  `CODECS="<video>,<audio>"`, `RESOLUTION`, `VIDEO-RANGE` (`SDR`, `PQ` for transfer 16, `HLG` for 18)
  and `FRAME-RATE` when known, pointing at `index.m3u8?audio=a`. One variant per audio choice would
  make the player switch tracks by itself; instead the audio list is returned in the session JSON
  and the player loads `index.m3u8?audio=N` for the chosen track.
- Text subtitles: `#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="subs",NAME=…,LANGUAGE=…,URI="subs/k.m3u8"`
  where each `subs/k.m3u8` lists `subs/k-n.vtt` for every video segment `n`, with the video's
  durations. A group holds at most one `DEFAULT=YES` (Matroska's flag defaults to on, so several
  tracks often carry it: the first wins) and no name twice (the later one gets a number).
- Every value that comes from the file (names, languages) is escaped for quoted strings.

### 9.2 Sessions (`stream::session`)

- State machine: `fetching_nzb → probing → checking → opening → ready`, or `failed(reason)`. The
  reason is a short fixed code (`nzb_unreachable`, `no_media`, `unsupported`, `incomplete`,
  `not_seekable`, `no_video`, `too_slow`) plus a user text; internal detail goes to the log only.
- `POST` is idempotent per (user, indexer, release token): a second call returns the running
  session. Limits: one session per user, three in total (settings later); a new one past the
  limit is refused with 429 and the reason.
- A session owns the release (`vfs::release`), the health result, the `remux::segmenter::Stream`,
  a small LRU of built segments (64 MiB), counters (segments served, stalls, gaps) and
  `last_access`. A reaper drops sessions idle for 2 minutes and cancels their prefetching.
- Everything is created in a background task; `GET /stream/{id}` reports progress without
  blocking. A panic in the task fails that session only.

### 9.3 HTTP

Admin only (the existing Principal check; every principal is an admin in v1, but the check is
explicit so a later role split cannot open it). Session ids are 128-bit random hex; a session
belongs to the user who created it and any other user gets 404. Cookies carry auth, so the media
URLs work in `<video>`/hls.js; the media routes are GET-only and send `Cache-Control: private,
max-age=3600` for segments and `no-store` for playlists. Errors are the usual envelope with
generic text. All media routes answer a single `Range: bytes=a-b` (also `a-` and `-n`) with `206`, `Content-Range`
and `Accept-Ranges: bytes`; an unsatisfiable range is `416`; several ranges are ignored (the whole body
is sent). Players that seek inside a segment, ffmpeg and Safari's native HLS among them, send them. `DELETE` stops a session at once. Media responses are excluded from gzip (they are already compressed), and the session id is validated as short alphanumeric text before any lookup so odd ids are a plain 404.

## 10. Text subtitles (`remux::vtt`, written before the code)

Each Matroska text track becomes one WebVTT document per video segment, listed in the master
playlist as `EXT-X-MEDIA TYPE=SUBTITLES`.

A track is spread over the whole film, so one document for the whole film means reading every byte
of it. On Usenet that took minutes, past hls.js's limit of 10 s to the first byte; each timeout
dropped the request and the next try began at the start, so no real film ever got its subtitles
while the reads starved the video (twice the film's size read before a third of it had
played). Per segment, the text costs nothing extra:

- Building video segment `n` passes the clusters that hold its subtitles, so the text blocks of
  every track are kept then. `subs/k-n.vtt` answers from them at once, and reads the clusters of
  segment `n` itself only if the video has not got there yet; that read is one segment long and
  shares the fetcher's coalescing and cache with the video.
- The request first gives the video up to 3 s to pass those clusters: subtitles and video move
  through the film together, and reading them on both sides fetched the film a second time.
- A subtitle can never stop the film. With one variant hls.js has nothing to switch to, so a
  subtitle document it fails to load is fatal to the player. A segment that exists is therefore always
  answered with `200` within 8 s, below hls.js's limit; if the text cannot be had by then the
  document has no cues and `no-store`, and that segment's cues are lost, with a warning in the log.
- A cue belongs to the segment its start falls in (segment 0 also takes what comes before the first
  keyframe). After a seek, a cue that began in the previous segment is not shown; the next one is.
- Codecs: `S_TEXT/UTF8` (SRT text), `S_TEXT/WEBVTT` and `D_WEBVTT/SUBTITLES` (the block holds the
  cue text, `BlockDuration` the length), `S_TEXT/ASS` and `S_TEXT/SSA` (the text is the last field
  of the dialogue line; the `Format:` line in CodecPrivate says which field that is). Blocks may be
  zlib-compressed (`ContentCompAlgo` 0, text tracks only) or have their header stripped. Image
  tracks (PGS, VobSub) are pictures, not text: §25 lays them over the film.
- Text is untrusted. Only `<i>`, `<b>` and `<u>` (and their closing tags) survive; the other tags
  subtitle files use (`<font>`, `<c>`, `<v>`, `<span>`, `<ruby>`, `<rt>`, `<lang>`, `<br>`, `<s>`)
  are removed so they do not appear as text; `&`, `<` and `>` are escaped otherwise; ASS override
  blocks `{...}` and SRT's `{\an8}` kind are removed, ASS drawings (`\p1` to `\p0`) are dropped and
  `\N`/`\n` become line breaks; `-->` in a cue is broken so it cannot end the timing line; empty
  cues and cues without a duration are dropped; control characters are removed.
- Times are `HH:MM:SS.mmm` from the track's timecode scale, plus the stream's video offset
  (`Stream::shift_ticks / 90` ms) which the caller passes in, so subtitles stay in step with the
  shifted video timeline. Each document says so with
  `X-TIMESTAMP-MAP=LOCAL:00:00:00.000,MPEGTS:0`: cue time 0 is time 0 of the fMP4 timeline.
- Bounds: at most 100 000 cues and 4 MiB of output per document, 1 MiB per block once inflated. The
  text kept for a session stays under 16 MiB: past that it is dropped and read again when asked
  for. Each block's text is copied out so a cluster is freed as soon as it is parsed.

## 11. Health check in detail (`vfs::health`, written before the code)

Runs once, before playback starts (§7.5). Input: one target per media-bearing file (its name and
`FileLayout`; the caller builds them from the `ArticleFile`s of the release), the `Fetcher`.

- **Sample**: for a file of `P` parts, the first and the last part always; plus parts spread evenly
  between them so that the sample has `clamp(ceil(2 % of P), 8, 200)` parts (never more than `P`).
  The choice depends only on `P`, so repeated checks ask the same questions.
- **Question**: `Fetcher::stat(id)` — true if some provider has the article (first the primaries,
  then the backups; a cached article counts), false if every provider answered `430`,
  `Unavailable` if a provider could not be asked and none had it (counted as missing, with a
  reason). A part the NZB does not list is missing without asking. At most 16 questions at once.
- **Throughput probe**: the middle four parts of the largest file are downloaded at blocking
  priority at once; MB/s = decoded bytes / wall time. They land in the cache, so the probe is not
  wasted. If none could be downloaded the verdict is at least `Degraded`.
- **Verdict**: `Failed` if the first or last part of any file is missing, or more than 10 % of the
  sampled parts are missing; `Degraded` if anything is missing (or the probe failed); else `Ok`.
  `reasons` lists what was found, in plain words for the UI; `missing` and `sampled` are counts.

## 12. The player (`web/src/pages/watch`, written before the code)

Route `/watch/:id`. The Play button on a Usenet search result posts `{indexer, token}` to
`POST /api/v1/stream` and navigates here with the session id; a 400 or 429 is shown on the result
row and nothing navigates.

### 12.1 States

1. **Preparing** (`fetching_nzb → probing → checking → opening`, §19 for what each line shows): one line per phase, the current one
   marked, the finished ones ticked. The page polls `GET /api/v1/stream/{id}` every 500 ms.
2. **Failed**: the server's `failure.message` (a fixed text, never internals) and a link back to the
   search. 404 on the poll (the session was reaped or stopped) reads "This stream has ended".
3. **Cannot play here**: the codec check (below) found nothing this browser can decode.
4. **Playing**: the player and, above it, the banners.

### 12.2 Codec check

Before any media request the page asks the browser about `video/mp4; codecs="<video>,<audio>"`
with `MediaSource.isTypeSupported` (and `navigator.mediaCapabilities.decodingInfo` where it
exists; an `supported: false` there also counts as a no). Video is never transcoded, so:

- Video not decodable: say so, name the family from the codec string (`avc1` H.264, `hvc1`/`hev1`
  HEVC, `av01` AV1) and who can usually play it (H.264 everywhere; HEVC in Safari and in Chrome or
  Edge with hardware decoding; AV1 in current Chrome, Edge and Firefox). No player is shown.
  H.264 is only "everywhere" for Baseline, Main and High: the profile byte after `avc1.` tells
  `6e` High 10, `7a` High 4:2:2 and `f4` High 4:4:4 apart, and those get their own wording. Measured
  in Playwright's Firefox 157 with libavcodec present: `isTypeSupported` and `decodingInfo` refuse
  them, `addSourceBuffer` throws `NotSupportedError`. Chromium 156 played a real High 10 file (62
  frames, none dropped); for 4:2:2 and 4:4:4 only its `isTypeSupported` was checked.
- That refusal is about the name. Firefox decoded the same High 10 file through Media Source once it
  was called `avc1.640032`, and three frames compared with Chromium's differ by 0.43/255 on average.
  So when High 10 is refused and the same string with `64` is accepted, the card offers **Try anyway**:
  `acceptHigh10` renames `avc1.6e` to `avc1.64` in `MediaSource.isTypeSupported` and
  `addSourceBuffer` for as long as the page is open, and hls.js runs with `useMediaCapabilities` off,
  because it would ask about the real name for anything above 1080p and drop the level. It is a choice
  and not the default because this is only measured on Linux with libavcodec; a Firefox whose decoder
  really lacks High 10 would give a black picture where the card gives an explanation. Rejected:
  rewriting the profile byte of `avcC` and `CODECS` on the server (a second init segment per session for
  one browser's naming rule) and a hls.js loader hook (more code doing the same rename).
- Video fine, the default audio not (AC-3 and E-AC-3 outside Edge and Safari, FLAC in old
  browsers): an AC-3 track gives way to its converted copy (§21) without a word, and only the form
  this browser plays is listed, under one entry per sound of the film. Otherwise the first audio
  track the browser can decode is chosen, and the menu says why. If none can be decoded the video
  plays without sound and the page says which codecs are missing.

### 12.3 Player

Video.js 10 (`@videojs/react`, exact version pinned in the lockfile) with its packaged video skin
and the hls.js engine (`HlsJsVideo` from `@videojs/react/media/hlsjs-video`; hls.js comes with
that adapter at the version it pins, and predatarr no longer imports it itself). The source is `master.m3u8?audio=N`. Where hls.js cannot run (iPhone Safari before
`ManagedMediaSource`) the engine falls back to the browser's own HLS by itself
(`preferPlayback` is left at its default).

The skin supplies: play/pause, a seek slider with the buffered range, time, volume (a popover on
touch devices), full screen with orientation lock, picture in picture, AirPlay and Cast buttons
where the browser offers them, a settings menu (playback speed, captions), captions through the
HLS subtitle renditions (WebVTT), tap/double-tap gestures on touch (double tap seeks ±10 s) and the
usual keys (space or k, j/l, arrows, m, f, 0-9), buffering spinner and an error dialog.
We keep none of our own controls, gestures or key handlers.

What predatarr adds, as children of the skin so that it also shows in full screen:

- **Audio menu.** Audio tracks are separate playlists (`?audio=N`), not HLS alternate renditions, so
  the skin's own audio-track menu cannot list them. A button in the top-right corner of the player
  (visible with the controls) opens a menu of the tracks (language, codec, channels). Choosing one
  loads the other playlist **at the current time**; the player keeps the paused/playing state, the
  playback speed and the chosen caption track (matched by language and name) across the switch.
- **"Waiting for Usenet…"** over the picture while the video is stalled waiting for data.
- **Position.** The position is saved every 5 s under the stream's `resume_key` (§12.5) and the chosen
  resume position is applied as the engine's start position.
- **No blur over the film.** The skin's `backdrop-filter` is switched off through its variables and
  the bar gets a flat dark tint: a GPU compositor left hard-edged, unblurred stretches in the bar.
- **Errors.** A segment that cannot be built is a 502 (not a 404). The player recovers from
  errors by itself (§12.8); the skin's error dialog appears only when it gives up.
- **Lock-screen metadata.** `navigator.mediaSession.metadata` carries the release name; play,
  pause and seeking come from the media element.

Hls.js workers are off (`enableWorker: false`): the CSP (§9.4) has no `worker-src blob:` and the
parsing load of one stream is small. The skin's stylesheet is bundled by Vite from the package;
no CDN, no remote registry, no copied vendor source.

Mobile, in particular: the controls are sized for touch, the volume slider is replaced by a
popover, full screen locks the orientation to landscape where the browser allows, and a double tap
on the left or right third seeks ∓/± 10 s.

### 12.7 Why Video.js 10 and not Vidstack or our own controls

Vidstack was the first choice (good touch gestures, hls.js underneath). On 2026-10-30 its package
was marked deprecated on npm: security fixes only until January 2028, with Video.js 10 named as the
successor and a migration guide. Building on it would mean a forced migration within about fourteen
months. Video.js 10.2 is released (React package, hls.js engine, packaged skin, gestures, hotkeys,
captions, AirPlay/Cast), so it was chosen. Rejected: the
shadcn "own the skin" path (it pulls source from a remote registry at install time and rewrites
global CSS; we want everything from the pinned npm package) and keeping the hand-written player
(touch gestures, orientation lock, Cast and AirPlay would all be ours to build and keep working).
Known cost: the skin's DOM and class names are private, so the audio button is styled only through
our own CSS module and the public `--media-*` custom properties.
### 12.4 Status

- `health.verdict = degraded`: "Some articles are missing from your providers; expect short
  glitches."
- `health.slow`: "Your providers download at X MB/s but this film needs about Y MB/s; expect
  stalls."
- While playing the page keeps polling every 5 s, which also keeps the server's idle reaper away,
  and shows the live gap counters (articles missing or unavailable, bytes zero-filled).
- A stalled video (`waiting`) shows "Waiting for Usenet…" over the picture. When no provider can serve,
  the same text says why and when the next try is: not answering (`breaker`, `retry_in_ms`) or, after a
  "try later" answer, on hold (`hold_ms`). A read waits out such a pause (20 s at most), so the wait is
  the normal case there and the note is what makes it readable.

### 12.5 Leaving and resuming

Leaving the page (route change, tab close) sends `DELETE /api/v1/stream/{id}` (a `keepalive`
fetch, so it survives unload), which frees the connections. The playback position is saved every
few seconds in `localStorage` under `resume_key`, a keyed digest of the release name that says
nothing without the server's key, so no release name stays in the browser; opening the same release offers to resume
from there ("Resume at 41:12" / "Start over") and applies the choice before playing.

### 12.6 Accessibility

Every control has a visible label or an `aria-label`; the seek bar is a `role="slider"` with
`aria-valuenow/min/max/valuetext`; focus rings use `:focus-visible`; the status banners are
`role="status"`.

### 12.8 Recovering from errors (2026-11-09)

A Usenet provider can pause for a minute (breaker, "try later" hold), and a segment the server
cannot build yet answers 502 `segment_failed`. hls.js's default budget (six tries over about half
a minute, ten seconds to the first byte) ran out long before that; Video.js then showed its error
dialog and the film stayed stopped until a reload. Now (`web/src/pages/watch/recovery.ts`):

- **Load policy.** Segments wait up to 60 s for the first byte and 180 s in all, and are tried 30
  times with a pause doubling from 1 s to 8 s (about four minutes). Timeouts, network failures
  (status 0), 5xx, 409 and 429 are tried again; other 4xx are not. Playlists get 6 tries. hls.js
  counts subtitle fragment errors into the same budget (§10), which this covers too.
- **Fatal network error.** The error is taken in hand before Video.js sees it (its `fatal` flag is
  cleared for the listeners after ours, so no dialog), the player says "Reconnecting…", and after
  a pause doubling from 2 s to 30 s it loads again at the current time (`startLoad(currentTime)`,
  error counts reset; the manifest again if it never arrived). This repeats for as long as the
  stream lives: there is no attempt limit.
- **404 or 401.** The stream or the login may be gone: the page asks the server about the session
  at once. If it has ended, the page says "This stream has ended" and the player goes away; that
  is the only way network trouble ends playback.
- **Fatal media error.** `recoverMediaError()`, on the second in a row `swapAudioCodec()` first
  (once per film), then further rebuilds with a growing pause. After six without a film segment
  buffered in between the player gives up: "Playback stopped: this browser could not decode this
  part of the video", and the skin's dialog shows.
- A buffered film segment (not a subtitle one) ends the run: counts reset, the note goes. While
  hls.js retries a segment by itself the same "Reconnecting…" note shows instead of a bare spinner.
- An audio switch makes a new hls.js engine; the adapter announces it with `loadstart` before
  loading, and the recovery follows it from there.

Tests: `recovery.test.ts` (policy, plan, the recovery against a fake engine) and
`Player.test.tsx` (wiring through `mediaRef`, the note, the dialog closed while reconnecting).
Not verified in a real browser against a real provider pause: hls.js's behaviour after
`startLoad` following a fatal error is taken from its source (1.6.19), not watched.

### 9.4 Content Security Policy

MediaSource plays from a `blob:` URL, which `default-src 'self'` forbids for media (found by the real
browser test: the video element failed with error 4 and a CSP violation in the console). The policy
gains exactly `media-src 'self' blob:`; scripts, images, frames, forms and connections are
unchanged, and `unsafe-inline`/nonces stay out. `blob:` here can only name objects the page itself
created.

The Video.js player (§12.3) injects one inline `<style>` element, the keyframes of its buffering
spinner. Without an exception the browser reports a violation and the spinner does not turn. The
policy gains `style-src-elem 'self' 'sha256-20mtW7QL/m+GnGSlicaFajrhxQFmju52t2iGt9eIJ9A='`: that
exact text and nothing else. Rejected: `'unsafe-inline'` (any injected style would run) and hiding the
spinner. The hash belongs to the pinned `@videojs/react` version; `docs/specs/streaming-probe/player.cjs`
fails when the browser reports any violation, so a package update that changes the text is caught.

## 13. Diagnostics for a debugging agent (written before the code)

A stream that failed used to leave one line in the log ("NZB has a DOCTYPE") and
nothing else to look at. The read-only AI API (docs/specs/ai-api.md §5) now shows the whole flow.

Every stream comes from a manual search, so nothing about one may name what was watched: no release
title, NZB subject, file name, track name or release link, in the logs or in this API. The player
gets the name from the normal API, for its owner alone. Errors and health reasons are written
without names where they are made, so a log line cannot carry one either.

- **Failure detail.** `StreamFailure` keeps the user text and the fixed code, and gains an
  internal `detail` (the error's text) that is *not* part of the normal API (`serde(skip)`); only
  `/ai/streams*` returns it. The detail never holds a secret (error types carry no URLs or
  credentials) or a name, and the AI layer scrubs what it returns anyway.
- **Timeline.** Every phase change is stamped, so a slow step is visible (`probing` 40 s means the
  provider answered slowly).
- **Summaries.** The NZB (files, parts, encoded bytes; at most 200 files), the release as assembled
  (every file with its size and recognised kind, the size and parts of the posted files behind the
  media) and the health result (verdict, reasons, sampled, missing, MB/s) stay on the session, also
  when it fails, so "no media" shows how many files of which kind the NZB did contain.
- **History.** A ring of the last 100 ended sessions survives a provider-settings rebuild of the
  registry and is dropped on restart.
- **Runtime counters.** Each pool counts dials (ok, failed), reuse, broken and cancelled returns,
  keeps its last dial error with the time, and reports connections in use against the cap and the
  breaker state; the fetcher reports its counters and the article cache.
- **The owner's view.** The Streams page (`/streams`, `GET /api/v1/usenet/status`) shows the same state
  without the AI API: running streams with a link to their player, the ended ones with the reason the
  player gave, and each provider's connections, "try later" answers and failures. Typed and narrower on
  purpose: fixed codes, counters and times. A failure's `detail` and a provider's error text stay with
  the AI API and the log, and it names no release, so the page can stay open on a shared screen.
- **A failed session no longer blocks a retry.** A failed session for the same release used to be
  returned again by "start", and counted toward the per-user limit, until it was stopped or reaped;
  after fixing a provider or an indexer the same release now starts a fresh session, and a failed
  session does not count toward the limits.

### 12.1 Back to the search (written before the code)

Stopping a stream used to land on an empty manual search, so the search had to be done again. The
search page now remembers itself for the browser tab (`sessionStorage`, key
`predatarr.manual-search.v1`): the form (text, kind, season, episode, chosen indexers and
categories), the narrowing filter, the sort, how many rows are shown and the last request. On
return it restores them and **runs the last request again** instead of storing the results: the
server answers it from its search cache, and the answer carries fresh release tokens (the stored
ones expire after the link lifetime, so replaying them would make Play fail). Stored data is
validated field by field and dropped when anything is off; a full or blocked storage just means the
page forgets, as before. "Stop and go back" and the browser's back button both land on the page as
it was.

## 14. More formats, natively (written before the code)

Decision (2026-10-30): fully native, no transcoding. A container is playable when its codecs are
ones a browser can decode; the rest is refused with a message naming the codec, never a black
player. Order of work: MP4/MOV, MPEG-TS/M2TS, AVI/FLV, compressed RAR and 7z.

### 14.1 What is playable, what is refused

| Source | Playable | Refused (reason shown) |
|---|---|---|
| Matroska/WebM | H.264, HEVC, AV1, VP9 (§40) + AAC, Opus, FLAC, MP3, AC-3, E-AC-3 | VP8,  MPEG-2, VC-1, MPEG-4 ASP (Xvid/DivX), DTS, TrueHD, PGS |
| MP4 / MOV / M4V | the same video codecs + AAC, MP3, Opus, FLAC, AC-3, E-AC-3 | the codecs above, QuickTime-only audio entries, fragmented files (first version) |

The browser, not the server, decides what it can decode (the player's codec check stays); the server
only refuses what it cannot put into fMP4 at all.

### 14.2 The facade

`remux::segmenter::Stream` becomes a facade over a backend chosen by sniffing the first bytes
(EBML → Matroska, `ftyp`/`moov`/`mdat`/`wide`/`free` → MP4). Sessions, playlists and the player use
the facade and need no change. Everything a backend must offer is what the Matroska one offers now:
the video and playable audio tracks with ready sample entries and codec strings, the segment plan,
`init_segment(audio)` and `segment(n, audio)` as pure functions, the duration, and optional text
tracks (Matroska only for now).

### 14.3 MP4 backend (`remux::mp4`)

- **Reading the structure.** Top-level boxes are walked by header only (64-bit sizes supported,
  `mdat` is jumped over), so `moov` at the end costs one small read. `moov` is read whole (capped at
  64 MiB): per track `tkhd` (id, size), `mdhd` (timescale, language), `hdlr` (video/sound/text),
  `stsd` (the first sample entry, kept as bytes), `stts`, `ctts` (version 0 and 1), `stss`, `stsz`,
  `stsc`, `stco`/`co64`, and `edts/elst`. Every count is checked against the box length and the file
  size; a table that points past the file is an error. Up to 5 million samples in all.
- **Sample tables.** Decode time, composition offset, size, file offset and sync flag per sample,
  built once. Unlike Matroska, MP4 stores real decode times and composition offsets, so nothing is
  derived: a fragment's `tfdt` is the source's own decode time, durations are the source's own
  (`stts`), segments tile exactly and no shift is needed.
- **Edit lists.** A leading empty edit delays the track by its duration; the first real edit's
  `media_time` is subtracted from the composition offsets (the usual B-frame case: presentation =
  decode + offset − media_time, so the offset may go negative, which `trun` version 1 allows). Audio
  priming (a positive `media_time` on audio) is not trimmed.
- **Sample entries are copied.** The `avc1`/`hvc1`/`av01`/`mp4a`/`ac-3`/`ec-3`/`Opus`/`fLaC` entry
  from the file goes into the init segment unchanged, so configuration, colour (`colr`), pixel
  aspect and HDR boxes survive. The codec string comes from the config box inside (`avcC`, `hvcC`,
  `av1C`, `esds` → object type and audio object type, `dOps`, `dfLa`, `dac3`, `dec3`).
- **Segments.** Cut at the video track's sync samples into pieces of at least 4 s. A segment holds
  the video samples from one sync sample to the next, and the audio samples whose decode time falls
  in the same interval (by time, across timescales). The bytes come from ranges merged when the gap
  between samples is under 128 KiB (interleaved files), read in parallel; an unwanted interleaved
  track is skipped, not downloaded.
- **Not in the first version.** Fragmented MP4 (`moof`), QuickTime version-1/2 audio entries, text
  tracks, `sidx`.

### 14.4 Status (2026-10-30) and what is left

Done and verified: Matroska/WebM, MP4/MOV/M4V (non-fragmented, ISO and QuickTime v1 audio entries),
both against ffprobe's packet lists and an independent ffmpeg decode, and in the real player.
These two cover nearly every video release on Usenet.

Not done, and why each is harder than a container reader:

- **MPEG-TS / M2TS.** There is no index. An exact VOD playlist needs the time of every keyframe,
  which means reading the whole file from Usenet. Options: (a) estimate segment durations from the
  first and last PTS and the byte offsets, cut each segment at the first keyframe at or after its
  nominal start (a pure function of the file), accept EXTINF values that are off by up to a GOP,
  and let the player re-sync on the real PTS; (b) a growing index built as playback proceeds
  (seeking ahead is limited). Annex B to length-prefixed conversion and building `avcC`/`hvcC` from
  the in-band parameter sets are needed either way.
- **AVI / FLV / WMV.** Containers are easy (AVI has `idx1`/OpenDML, FLV has tags), but the usual
  codecs are not browser-decodable (Xvid/DivX = MPEG-4 ASP, VC-1, Sorenson, WMA): with no
  transcoding they would be refused by name. H.264 in AVI or FLV is the only playable case.
- **Compressed RAR / 7z.** A compressed member can only be decoded from its start, so seeking
  costs fetching and decoding everything before the target; playback from the start works. RAR5
  and RAR3 need LZ (and RAR3 PPMd) decoders with filters, 7z needs LZMA/LZMA2.

The next step for any of these is its own design pass; none of them blocks the common cases.

## 15. Native formats, second round (written before the code)

Rule for this round: everything in Rust, built here when no good Rust implementation exists, and
every new piece tested until it behaves like the non-Rust tool it replaces: ffprobe and ffmpeg for
container and codec facts, 7-Zip for 7z, libarchive/unrar for RAR. Fixtures are generated or fetched
in throwaway containers and kept small; oracles are the tools' own output, compared exactly.

### 15.1 Backend interface

`segmenter::Stream` wraps a `Box<dyn StreamBackend>`. A backend is one container format:
video and audio choices with ready sample entries and codec strings, the segment plan
(`segment_count`, `segment_ms`, `duration_ms`), `init_segment(audio)` and `segment(n, audio)` as pure
functions of the file, and optional text tracks (`mkv_index`, `source`, `subtitle_tracks`,
`shift_ticks` have defaults). `Stream::open` sniffs the first bytes and tries the backends in turn;
a format is added by one sniff block and one backend file. A codec a browser cannot play is refused
by name (`CodecError::Unsupported`), never played as a black picture.

### 15.2 MPEG-TS and M2TS (`remux::ts`, `remux::tsstream`)

- **Framing.** 188-byte packets, 192 (M2TS: a 4-byte timestamp before each packet) or 204
  (Reed-Solomon trailer): chosen by checking sync bytes (0x47) at the stride over the first
  kilobytes, and re-synchronised after damage.
- **Tables.** PAT → PMT: elementary streams by PID and `stream_type` (0x1B H.264, 0x24 HEVC, 0x0F AAC
  ADTS, 0x11 LATM refused, 0x81/0x06+descriptor AC-3, 0x87/0x06+descriptor E-AC-3, 0x03/0x04 MP3
  (layer III only); MPEG-2 video, VC-1, DTS, TrueHD, PCM and graphics are refused or ignored by name).
  Language comes from the ISO-639 descriptor.
- **Elementary streams.** PES reassembly with PTS/DTS (33 bit, unwrapped). H.264/HEVC arrive as
  Annex B: converted to length-prefixed NAL units, with `avcC`/`hvcC` built from the in-band
  SPS/PPS/VPS (profile, level, chroma, bit depth, NAL length size 4). ADTS AAC becomes raw frames
  plus an AudioSpecificConfig; AC-3/E-AC-3/MP3 frames are cut on their own syncwords with sizes from
  their headers (and `dac3`/`dec3` from the first frame, as for Matroska).
- **No index, so no exact keyframe list.** The playlist is **time based**: segment `n` nominally
  covers `[n·6 s, (n+1)·6 s)` of the presentation timeline starting at the first PTS. Its real
  boundaries snap to the first video keyframe (random-access indicator, else an IDR/IRAP NAL) at or
  after each nominal time, found by a **PTS search over byte offsets** (interpolating from the
  measured bitrate, then bisecting; each probe reads about one article), a pure function of the
  file. Segment `n` is the bytes between boundary `n` and `n+1`; audio is read with a margin either
  side (it trails video in the multiplex) and selected by PTS. Playlist time and real time differ
  by less than one GOP at any point and never accumulate, so seeking stays right on a two-hour film.
  Duration comes from the first and last PTS (the tail is read once at open).
- **Timing.** Decode and presentation times come from PES DTS/PTS in 90 kHz, so fragments tile as
  they do for MP4 (the next `tfdt` equals the previous end), with the video's start offset applied
  to audio and video alike.
- **Refused.** Scrambled streams, MPEG-2/VC-1/DTS/TrueHD, files without a keyframe in the first
  megabytes. Test oracle: ffprobe packet lists (pts, dts, size, keyframe) of ffmpeg-made TS and
  M2TS files; an independent ffmpeg decode of the output.

- **As built.**
  - The timeline's zero is the DTS of the first keyframe (anything before it is dropped); the
    nominal step is `max(6 s, longest keyframe interval seen in the first 8 MiB, rounded up to whole
    seconds)`, so each step holds a keyframe. The segment count is the number of steps that start at
    or before the last keyframe in the tail (read at open, growing to 32 MiB when needed).
  - The search bisects on the smallest PTS of the video PES units starting in a 256 KiB window
    (no bitrate interpolation: it needed no more than eight probes on a 50 MB file) down to two
    windows, then scans forward from a window before the lower bound until a keyframe with
    `PTS >= target`. Nothing from earlier requests is used for the answer; answers are only
    memoised. A scan stops after 96 MiB.
  - One PES carries one access unit (what muxers do for video); a keyframe is an IDR (H.264) or
    IDR/CRA/BLA (HEVC) NAL in the PES. Delimiter NAL units are dropped, parameter sets stay in band.
  - The audio window is the segment's bytes plus a margin of about 1.5 s of the file's average rate
    (1 to 16 MiB). A frame belongs to the segment whose boundary keyframes' PTS bracket its PTS; the
    first segment starts at the timeline's zero, the last runs to the end.
  - Private-data streams (`0x06`) without an AC-3/E-AC-3 descriptor are identified by their first
    frame (ffmpeg writes M2TS AAC that way). Audio the codec layer cannot describe is left out.
  - A later keyframe interval longer than the nominal step can make a segment empty; it is served as
    a valid segment with no samples and the player steps over it.
  - HEVC access units differ from ffprobe's packet sizes by the zero byte of a four-byte start code
    (ffmpeg's parser hands it to the previous packet); the NAL units are identical.
  - Files over 12 h are refused (the 33-bit clock could not be unwrapped unambiguously).

### 15.3 AVI and FLV (`remux::avi`, `remux::avistream`, `remux::avc`, `remux::flv`, `remux::flvstream`)

- **AVI.** RIFF `hdrl` (avih, strl: strh, strf, indx), `idx1` and OpenDML `indx`/`ix##` super
  indexes give every chunk's offset and keyframe flag; chunks are frames. `idx1` offsets are
  counted from the `movi` list type or from the file start: the first stream chunks decide which
  (all of the first eight must be found where the base says). A file with no index is refused
  (finding the chunks would read the whole file).
  Playable only when the codec is: H.264 (`H264`/`avc1`/`X264`, Annex B or length-prefixed) and
  audio MP3 (0x55), AAC (0xFF with its AudioSpecificConfig), AC-3 and E-AC-3 (0x2000, told apart
  by the bitstream id). XviD, DivX, MPEG-4 ASP, MS-MPEG4, MJPEG, WMV, MPEG-1/2, uncompressed
  video and HEVC (rare in AVI; no `hvcC` is built) are refused by name; audio the player cannot
  use (PCM, WMA, DTS, Vorbis) is left out of the audio list and the video still plays.
- **Time.** AVI stores no pts. Frame time is the stream's `dwScale/dwRate` per frame (an empty
  chunk is a dropped frame: the previous one lasts one period longer). Audio time is one period
  per chunk (`dwSampleSize` 0) or per `dwSampleSize` bytes; empty audio chunks are padding.
- **H.264 without configuration.** `avcC` is built from the SPS/PPS in the strf extra data and
  the first keyframe; Annex B access units become 4-byte length-prefixed samples with parameter
  sets, delimiters and end markers dropped (the configuration carries them).
- **B-frame order.** The picture order count (type 0) of each frame's first slice is decoded from
  the slice header (SPS/PPS parsed minimally), the frames of each IDR group are ranked by it, and
  a frame's presentation time is the decode time of the frame shown at its rank, plus one
  constant delay (the largest `decode - display` measured on the first 48 frames, reading 8 KiB
  of each). The audio starts at the same delay. Streams with another order count type are played
  in decode order.
- **FLV.** Tag walk with `onMetaData` (duration, keyframes `times`/`filepositions` when present),
  AVC/HEVC (enhanced FLV) and AAC/MP3 tags; without keyframe metadata the index is built by
  scanning the video tag headers (tags are contiguous, so this reads the whole file; a size cap
  refuses what it cannot scan cheaply). The tag table is turned into the MP4 sample tables
  (`remux::mp4::Mp4File`) and played by the MP4 backend, so both formats share the segmenter.
- **Refused** like AVI: Sorenson H.263, VP6, Screen Video, Speex, Nellymoser.

### 15.4 7z (`vfs::sevenz`) and compressed RAR (`vfs::rarlz`)

- **7z.** Signature header, (possibly LZMA-encoded) header with streams info, folders, coders,
  substreams, file names and sizes, and multi-volume `.7z.001`. Methods: Copy (the case for video:
  streamed by offset like stored RAR), LZMA, LZMA2 (own decoder in Rust), Delta/BCJ x86 filters.
  Encrypted (AES) and solid folders that start before the wanted file are refused unless they are
  Copy. Oracle: 7-Zip (`7zz`) lists and extracts the same archives byte for byte.
- **Compressed RAR.** RAR5 LZ + filters (E8/E8E9/ARM/delta), RAR4 LZ and PPMd variant H in Rust, as
  a sequential decoder behind the `ReadAt` interface: a forward seek decodes ahead, a backward seek
  inside the retained window is free, one before it restarts from the member's start. Oracle:
  libarchive (`bsdtar`) and `unrar` extract the same members byte for byte.
- **Both** stay behind the same limits as the rest: output size caps, window caps (dictionary up to
  the archive's own limit but never above 1 GiB), step counters so hostile input cannot spin.

## 16. Resource limits found in review (written before the code)

Three gaps found while reviewing the streaming code for abuse by hostile content (an uploader
controls the NZB, the articles and the video; the admin only chooses what to play):

1. **Memory.** A segment is built in memory (up to 1 GiB), and several can be built at once. The
   cap drops to 384 MiB (a 6 s segment of a 4K remux at 100 Mbit/s is about 75 MB) and at most three
   segments are built at any moment in the whole process (a semaphore); the others wait. Worst case
   is about 1.2 GiB, not 3 GiB per session.
2. **Bandwidth.** Assembling a release fetches the first article of every file to learn its size,
   name and first bytes. Files that cannot be media or archives are not fetched: names ending in
   `.par2 .nfo .sfv .srr .srs .txt .jpg .jpeg .png .diz .url .md5 .sha1`. At most 2000 files are
   probed; a release with more is refused by name (a hostile NZB of 10 000 files would otherwise cost
   about 7 GB of Usenet quota before anything plays).
3. **Untrusted text in the AI API.** Subjects, file names and error details come from posters and
   are returned by `/ai/streams*`. Those answers now say so (`untrusted_text`) so an agent treats
   them as data, never as instructions; lengths are already capped.

### 15.5 7z details (decisions made while building it)

- **Decoder shape.** `vfs::lzma` is a *resumable* decoder over a sync byte source: it decodes whole
  symbols until a requested number of output bytes is reached, keeping range coder, probabilities,
  state, repeat distances and the dictionary between calls. The dictionary is a ring that grows
  with the output (never allocated up front from a header's claim) and is capped at 1 GiB. A match
  is clamped to the remaining output; an LZMA2 chunk's header, sizes and reset bits are validated.
  Filters (Delta, BCJ x86) wrap a decoder and process the output with a carried tail.
- **Reader shape.** `vfs::seqread` runs a pull decoder on a blocking thread, feeding it bytes from
  an async `ReadAt` through `Handle::block_on`, and presents the output as a `ReadAt`: a forward
  read decodes ahead, the last N MiB of output stay in a ring (backward reads inside it are free,
  earlier ones restart the decoder from the start), the decoder is never more than a read-ahead
  bound beyond what was asked, and dropping the reader stops the thread.
- **Damage.** A decoder that failed is dropped and the place remembered. Reads past it fail the same
  way at once; reads before it come from the window or a new decoder. Asked to go on, a decoder whose
  state is broken makes up data, which a player that read on behind the damage got until 2026-12-26.
  RAR's PPMd model could also run through memory that holds no symbols, for up to billions of rounds (a
  debug build panicked there).
- **7z reader.** Copy members are streamed by offset (extents of the packed streams, volumes joined
  with `Composite`); LZMA/LZMA2 members go through `seqread`. Anything not reachable without
  decoding something else first is refused with a reason: AES, solid folders where the wanted
  member is not first and the coder chain is not Copy, unknown coders, headers over the caps.

**Status (7z, implemented).** `vfs::lzma` (LZMA, LZMA2), `vfs::filters` (Delta, BCJ x86),
`vfs::sevenz` (container, encoded headers, multi-volume through the joined source), `vfs::seqread`
(window 8 MiB, forward skip by decoding, restart for far backward seeks) and the release glue are
checked against 7-Zip 24.09 (`tests/fixtures/7z/gen.sh`). Refused by name: AES, BCJ2, PPMd, other
methods, dictionaries over 256 MiB, a file in the middle of a compressed block. File CRCs are not
verified while streaming (header CRCs are). A far seek in a compressed film re-decodes from its
start; that cost is inherent to LZMA and is why solid blocks stay refused beyond the first file.

### 15.6 Compressed RAR as built (`vfs::rarlz`, `vfs::rarppm`)

Status: done and checked against libarchive on its own test archives.

- **Layers.** `rar` reads the headers (it now also keeps each member's unpack version, dictionary
  size and CRC32) and chains the packed pieces of a member across volumes like stored data.
  `rarlz::RarStream` unpacks one member front to back from a `Read`; `seqread::SeqFile` (§15.5)
  turns that into `ReadAt`; `InnerFile::open` returns the stored `Composite` or the `SeqFile`.
- **RAR5.** Block headers with their checksum byte, the 20-symbol bit-length code, the four Huffman
  tables (main 306, distance 64, low distance 16, repeat 44), LZ with the four recent distances,
  and the filters Delta, E8, E8E9 and ARM. A filter is applied to a copy when its block has been
  decoded; the window keeps the unfiltered bytes because later matches refer to them.
- **RAR 3.x/4.x** (unpack versions 29 and 36). LZ with delta-coded tables, the low-distance
  repeat, PPMd variant H (`rarppm`: the model, its sub-allocator and RAR's range coder, which keeps
  `(range / total) * (total - low)` after an escape where 7z's keeps the remainder), switching
  between the two inside a file, and the VM filters. The VM is not interpreted: a filter program is
  accepted only when its length and CRC32 are those of one of RAR's standard programs (E8, E8E9,
  Itanium, Delta, RGB, Audio), the way unrar itself recognises them; anything else is refused by
  name ("custom RAR filter program"). Versions 15, 20 and 26 are refused.
- **Limits.** The window is the dictionary the header states (at least 8 MiB when the member is
  larger, at most the member's size), never above 1 GiB; a match may not reach before the first
  byte; no more than 8192 pending filters, none over 4 MiB or overlapping; output stops at the
  stated size; the CRC32 is checked when the member is complete; a stream that ends early is an
  error. Not done on purpose: BLAKE2sp verification (CRC32 only), solid archives, encryption.
- **Random access.** Through `SeqFile`: a read inside its window is a copy, a read ahead decodes
  forward, a read before the window restarts the decoder from the start of the member.
- **Fixtures** (`tests/fixtures/rar/compressed`, libarchive's, with `expected.tsv` from `bsdtar`):
  every member decodes to the same SHA-256 as `bsdtar` extracts, including the 20 MB many-block
  text and the 241 MB PPMd/LZ switching one (`cargo test --release -- --ignored`). 7-Zip (`7zz`)
  cannot open these RAR files and `unrar` is not packaged for Alpine, so libarchive is the oracle.
  Damaged, cut and random inputs end in an error or in the right bytes, never a panic or a hang; a
  member of a damaged archive gives the same bytes or an error wherever it is read from
  (`tests/stream_props.rs`, over RAR, 7z and ZIP). The PPMd model reads 60 valid and 384 damaged
  streams exactly as libarchive's does.

## 17. Transcoding MPEG-4 part 2 (XviD, DivX) to H.264 (written before the code)

Decision (2026-10-30): files whose video is MPEG-4 part 2 (MPEG-4 ASP: XviD, DivX 4/5/6,
FMP4, MP4V, in AVI or Matroska) play, by converting the video on the server. This reverses "video is
never transcoded" (§0, §14) for this one codec; every other codec the browser cannot decode (MPEG-2,
VC-1, Sorenson, WMV, MJPEG, HEVC/AV1 where unsupported) stays refused by name. All of it is Rust: no
ffmpeg, no libx264, no FFI.

### 17.1 Why a transcode and nothing cheaper

No browser decodes MPEG-4 part 2, and there is no lossless repackaging into a codec browsers do
decode. The pictures have to be decoded to raw frames and encoded again as H.264, which every
browser decodes. Rejected: a WASM decoder drawing to a canvas in the browser (a second player
without Video.js, Cast, AirPlay, picture-in-picture), and keeping the refusal.

### 17.2 Parts

```
packets (AVI/MKV, copied from the file)
   -> codec::mpeg4::Mpeg4Decoder      Frame (I420, display order)
   -> codec::h264enc::H264Encoder     H.264 access units (length-prefixed, Constrained Baseline)
   -> the existing fMP4 writer, with the file's own audio copied as before
```

New top-level module `src/codec` (`#![forbid(unsafe_code)]` and the same panic-free lints as
`remux`: no unwrap, expect, indexing or unchecked arithmetic; input is untrusted).

```rust
// src/codec/mod.rs
pub struct Frame { pub width: u32, pub height: u32, pub y: Vec<u8>, pub u: Vec<u8>, pub v: Vec<u8> }
// 8-bit I420, no padding: y is width*height, u and v are (width/2)*(height/2); width and height even.
pub const MAX_PIXELS: u32 = 1920 * 1088;     // larger streams are refused
```

**Decoder** (`src/codec/mpeg4/`):

```rust
pub struct Mpeg4Decoder { .. }
impl Mpeg4Decoder {
    pub fn new() -> Self;
    /// Optional codec config (the VOL header: AVI stream-format extra data, Matroska CodecPrivate).
    pub fn with_config(config: &[u8]) -> Result<Self, Mpeg4Error>;
    /// One container packet in; the frames that became ready, in DISPLAY order (0, 1 or more:
    /// B-frame reordering delays output, a DivX "packed bitstream" packet holds two VOPs, an N-VOP
    /// repeats the previous picture).
    pub fn decode(&mut self, packet: &[u8]) -> Result<Vec<Frame>, Mpeg4Error>;
    /// The frames still held back at the end of the stream.
    pub fn flush(&mut self) -> Vec<Frame>;
    /// Picture size once a VOL header was seen.
    pub fn size(&self) -> Option<(u32, u32)>;
}
```

Scope: Simple and Advanced Simple profile: I, P and B VOPs, N-VOPs, 4MV, half- and quarter-pel
motion (`quarter_sample`), direct mode, both quantisation types (H.263 and MPEG, default and
custom matrices), AC/DC prediction, resync markers, packed bitstream, `low_delay`, VOP time
increments. Refused by name (`Mpeg4Error::Unsupported("...")`): interlaced coding, binary and gray
shape, the studio profile, sprites and global motion compensation (GMC, S-VOPs), data partitioning
(all of it, not only with RVLC), scalability, NEWPRED, reduced-resolution VOPs, more than 8 bits per
sample, and a VOL header that changes the picture size inside the stream. A damaged VOP never panics
and never stalls: what could not be decoded is copied from the previous picture (concealment) and the
error is returned for the packet only when no frame can be produced. The IDCT is Xvid's (the one
`ffmpeg -idct xvid` uses), so output is bit-exact against ffmpeg for the same stream.

Output: the pictures are `Frame`s cropped to the display size rounded up to even numbers (`size()`
says which), in display order. A dropped frame (N-VOP) repeats the last picture shown, except in a
stream that is packed (a packet that held two VOPs was seen, or the user data says so), where the lone
N-VOP is the stub that stands in for a B-picture that travelled inside the previous packet and yields
nothing, so the number of pictures equals the number of displayed slots either way.

**Encoder** (`src/codec/h264enc/`):

```rust
pub struct EncoderConfig { pub width: u32, pub height: u32, pub fps_num: u32, pub fps_den: u32, pub qp: u8 }
pub struct H264Encoder { .. }
impl H264Encoder {
    pub fn new(cfg: &EncoderConfig) -> Result<Self, EncodeError>;
    /// The parameter sets, without start codes (for the avcC box).
    pub fn sps(&self) -> &[u8];
    pub fn pps(&self) -> &[u8];
    /// One picture. `idr` forces an IDR picture (the first picture of every segment).
    pub fn encode(&mut self, frame: &Frame, idr: bool) -> Result<Encoded, EncodeError>;
}
pub struct Encoded { pub avcc: Vec<u8> /* 4-byte length-prefixed NAL units */, pub idr: bool }
```

Constrained Baseline (profile_idc 66, constraint_set1), CAVLC, no B-frames (so decode order is
display order and there are no composition offsets), one reference frame, I16x16 + I4x4 intra and
P_L0_16x16 / P_Skip inter with integer-pel motion search and half/quarter-pel refinement as speed
allows. The encoder keeps its own reconstruction exactly as a decoder would produce it. The
deblocking filter is implemented (or switched off in the slice header with
`disable_deblocking_filter_idc = 1` if the implementer decides so and says so). Fixed quantiser
(`qp`, default 26 and chosen so that the result looks like the source at 2 to 4 Mb/s for SD);
no rate control in the first version. Width and height not a multiple of 16 use frame cropping in the
SPS.

### 17.3 Segments

The playlist is cut every 4 s by time (not at the source's keyframes), the first picture of each
segment is an IDR picture. Segment `n` is still a pure function of (file, n, audio track): the
backend finds the source keyframe at or before `n * 4 s` (the packet index of the AVI or Matroska
file, as for copying), decodes forward from it, drops the pictures before the segment start, and
encodes the pictures in `[start, start + 4 s)`. Frame times come from the container (Matroska block
times; AVI: the chunk number times the frame duration; the decoder's output order is display order,
so the n-th output frame takes the n-th smallest time). The init segment carries an `avc1` entry
built from the encoder's SPS and PPS (`avcC`), the same for every segment.

### 17.4 Cost and limits

- A conversion runs on the blocking pool; at most half the CPU cores (at least 1, at most 8) run at
  once, others wait. That number is derived from the machine, not a setting. The segment build
  semaphore (§16) stays in force.
- Streams with more pixels than `MAX_PIXELS`, or a frame rate above 60, are refused by name.
- The setting "Convert XviD and DivX video to H.264" (table `stream_settings`, default on, read when a
  stream starts) can turn it off, which restores the old refusal. `GET/PATCH /api/v1/usenet/settings`,
  a checkbox in the Usenet card, and the AI API's `/ai/usenet/runtime` shows it. The player page
  says "This film is converted for your browser on the server" (`video_converted` in the stream info).
- Scope of the first version: AVI files (the usual home of XviD and DivX). MPEG-4 part 2 in Matroska
  (`V_MPEG4/ISO/ASP`) and MP4 (`mp4v`) keeps being refused by name.
- Expected speed: the decoder does about 300 to 420 pictures/s and the encoder 125 to 150 pictures/s
  at 640x480 on one core (§17.7), so a 4 s segment of 25 fps video is built in about a second, plus
  the decoding from the keyframe before it.

### 17.5 Tests (all in containers; ffmpeg only inside throwaway containers, never in the product)

- Decoder vs ffmpeg: fixtures made with `ffmpeg -c:v mpeg4 -vtag XVID` (and `FMP4`, `DIVX`) in AVI and
  Matroska with different options (`-bf 0/2`, `-flags +qpel`, `+mv4`, `-mpeg_quant 1` with custom
  matrices, `-g`, resync markers `-error_rate`/`-flags +aic`), small (about 64x48 to 320x240, 1 to 3 s).
  Every output frame equals `ffmpeg -idct xvid -i f -f rawvideo -pix_fmt yuv420p` byte for byte.
- Encoder vs ffmpeg's H.264 decoder: ffmpeg decodes the encoder's output and every frame equals the
  encoder's own reconstruction byte for byte (this proves the bitstream), and the PSNR against the
  source frames is reported (target above 35 dB at the default qp).
- Never-panic property tests (truncated, bit-flipped, random input) for both.
- End to end: an XviD AVI and an XviD-in-Matroska release play through the HLS routes of the API
  test; the segments decode with ffmpeg without a warning, and the pinned Playwright Chromium (it
  decodes H.264) plays and seeks the converted film through the real page (`player.cjs` style).
- A real-world sample (an actual XviD release) has not been available; the report says so.

### 17.6 Not done in the first version

Interlaced sources, GMC if skipped, B-frames and CABAC in the output, rate control, hardware
encoders, more than one transcode quality, converting other codecs.

### 17.7 Measured (filled in when built)

**Encoder (`src/codec/h264enc`, 2026-10-30).** Constrained Baseline, CAVLC, one slice per picture,
Intra16x16 + Intra4x4, P_Skip and P_L0_16x16 with quarter-sample motion (integer diamond search,
then half and quarter refinement from precomputed half-sample planes), the deblocking filter (always
on, offsets 0), fixed quantiser, no rate control, no B-frames, no CABAC. Sizes that are not a
multiple of 16 are padded by edge replication and cropped in the SPS.

- *Bit-exactness:* every stream decodes in ffmpeg 6.1 (inside `alpine:3.22`, never in the product)
  to exactly the encoder's own reconstruction, with no warning at all: 565 of 565 (10 sizes from
  16x16 to 320x240 including 34x18, 66x34, 98x50, 130x66; 4 contents; qp 0 to 51; IDR patterns).
  The matrix reached every Intra16x16 mode (14k, 4k, 10k, 25k macroblocks for V, H, DC, plane), all
  nine Intra4x4 modes (70k to 207k blocks each), all four chroma modes, all 16 fractional motion
  positions, motion vectors that point outside the picture (2.4k), P_Skip (40k), P_L0_16x16 (58k),
  intra macroblocks inside P pictures (61k), 1.2k IDR pictures, and every entry of the coeff_token
  (all four nC tables and the chroma DC table), total_zeros, run_before and level-escape tables. The
  tests of the tables alone (prefix-free, complete, the standard's worked example) found three typos
  in tables written from memory; ffmpeg found one swapped mode map. `tests/fixtures/h264enc` holds
  five oracles that `cargo test` reproduces without docker; `gen.sh` regenerates and verifies them.
- *Quality and size* (640x480, 25 fps, an IDR every 30 pictures, luma PSNR / bit rate): testsrc-like
  bars and a moving box: qp 22 47.5 dB 1.6 Mb/s, qp 26 43.4 dB 0.66 Mb/s, qp 30 39.2 dB 0.25 Mb/s;
  Mandelbrot zoom (much detail, global motion): 51.6 dB 1.7 Mb/s, 48.7 dB 1.2 Mb/s, 45.7 dB 0.80 Mb/s;
  moving gradient: 52.1 dB 1.0 Mb/s, 48.2 dB 0.86 Mb/s, 44.4 dB 0.85 Mb/s; full-range random noise
  (worst case, incompressible): 39.6 dB 75 Mb/s, 35.6 dB 64 Mb/s, 31.6 dB 55 Mb/s. These clips are
  synthetic and cleaner than film: real XviD material will cost more bits at the same qp.
- *Speed* (release build, one core, 640x480, including the PSNR pass of the measuring test): 125 to
  150 pictures per second on the three structured clips, 19 to 20 on noise. Target (60) met on
  structured content; the noise figure is the worst case of a residual-bound encoder.
- *Not done / not verified:* no rate control (a fixed qp gives a variable bit rate), no B-frames,
  no CABAC, no multiple slices, no mode decision by real rate-distortion cost (SAD plus a bit-cost
  estimate decides), so a decent chunk of compression efficiency is left on the table; the output
  was checked against ffmpeg's decoder, not against a hardware decoder or a browser (the end-to-end
  integration test will play it in Chromium).

#### MPEG-4 part 2 decoder (`src/codec/mpeg4`, built 2026-10-30)

**Verified against ffmpeg.** Eleven AVI streams, one Matroska stream and one synthetic elementary
stream (`tests/fixtures/mpeg4`, 712 KB) decode to pictures whose SHA-256 equals ffmpeg's
(`-flags +bitexact -idct xvid`) for every picture: P pictures with half-pel vectors, B pictures
(direct with and without delta, forward, backward, interpolated, copy of a skipped macroblock),
quarter-pel in all 16 positions for 16x16 and 8x8 blocks, four vectors per macroblock, MPEG
quantisation with default and custom matrices and mismatch control, H.263 quantisation, AC/DC
prediction including prediction across a quantiser change, intra DC coded with the coefficient code,
macroblock quantiser changes, all three escape codes, `no_rounding` P pictures, a size off the 16x16
grid, video packets with resync markers, and Matroska with the VOL header in CodecPrivate. A coverage
test lists the paths the streams reach and fails when one stops being reached. Three deliberate
breakages of the decoder (half-pel rounding, the sign of a direct-mode vector, the quantiser rescale
of AC prediction) each fail the fixtures they should.

**Other tests.** Packed bitstream (B pictures moved into the preceding packet with a stub N-VOP after
each) decodes to the same pictures as the unpacked stream; a dropped frame repeats the last picture;
sizes of 8191x8191 and 1920x1089 are refused before anything is allocated; every refused feature is
refused by name; truncated, bit-flipped and random packets never panic and never change the picture
size (3000 randomly corrupted streams, 50,899 pictures and 2,550 refused packets, in a debug build with
overflow checks and in a release build); a picture cut off halfway is finished from the previous one.

**Speed** (release build, one core, includes the copy into `Frame`s): 640x480 at 300 to 420 pictures
per second (testsrc2 at 2.3 MB for 8 s, 420 pictures/s; mandelbrot with four vectors and quarter-pel
at 5.4 MB for 8 s, 300 pictures/s), about twelve to seventeen times real time at 25 pictures per second.

**Not covered, and why.**
- No real XviD or DivX release was available. Every stream was made by ffmpeg's `mpeg4` encoder (or
  by the test writer), so encoder quirks of real files are untested: the compatibility workarounds
  ffmpeg applies for old DivX 4/5 and XviD builds (edge handling of builds up to XviD 1.1.0 / DivX 5.0.1,
  DivX's chroma rounding for quarter-pel, direct-mode block size of DivX) are not implemented.
- Not decoded (refused by name): GMC/sprites (XviD's `-gmc`), interlaced coding, data partitioning,
  scalability. XviD files made with GMC or interlaced coding will be refused.
- Dequantised coefficients are clamped to 12 bits as the standard (and Xvid) require; ffmpeg does not
  clamp intra coefficients. The two agree on every stream an encoder produces. On a first, absurd
  synthetic stream (coefficients far outside real data) ffmpeg's x86 inverse DCT differed from the C
  algorithm this decoder follows in 3 pixels of one picture, so the comparison streams stay well inside
  the range.
- The macroblock-level concealment copies the previous picture; it does not guess vectors.
- The data-less VOP ("not coded") handling in packed streams relies on a packet that held two VOPs
  (or DivX user data) having been seen before a stub arrives.

#### Integration (AVI, built 2026-10-30)

`remux::transcode` (`Prepared::new` looks at the first keyframe, `convert` decodes from the keyframe
before a segment and encodes the pictures of the segment) and `AviStream::open_converted` (the plan is
cut by time every 4 s; the init segment carries the encoder's `avcC`; audio is copied as before).
`StreamError::Convert` (failure code `convert`) is a conversion that failed. Verified: the
XviD AVI fixture converts to 144 pictures like ffmpeg's own decode of it; ffmpeg decodes the converted
stream without a warning (Constrained Baseline, 320x180, 24 fps) at 41.6 dB PSNR against its
decode of the original; the API test plays it through the HLS routes and refuses it again when the
setting is off; the pinned Playwright Chromium plays and seeks it through the real page (the picture
is the film: `docs/specs/streaming-probe/player.cjs`). Not verified: a real XviD/DivX release
(every test file came from ffmpeg's own MPEG-4 encoder), a long film (the fixtures last 6 s),
HD sizes and the CPU load of several streams, the speed of the whole path at 720x576 (only the
decoder's and the encoder's own figures above).

## 18. Encrypted archives (written before the code)

Releases whose RAR or 7z archive is encrypted play when the indexer
offered the key, instead of failing with "encrypted archive". All in Rust (AES, the key derivations and
the archive formats); no unrar, no 7z, no FFI.

### 18.1 Where the key comes from

The key is only used when the indexer gives it. Three places, in this order, tried one after the other
until one works (at most 8 candidates):

1. the NZB's head: `<head><meta type="password">key</meta></head>` (what uploaders' tools write);
2. `{{key}}` at the end of the release title (the convention of Usenet downloaders), taken from the
   search result's title when the stream starts;
3. nothing else: no guessing, no common-password list, no key typed by hand in this version.

`nzb::Password` carries it: `Debug` prints nothing, the bytes are wiped on drop, at most 256 bytes
without control characters. It lives in memory for the life of the stream session and is never logged,
shown on the page or returned by the AI API. It is stored only when the user saves the release to the
NZB Library, and then sealed (nzb-library.md). The title is stripped of `{{key}}` before the grab is
written to the request log.

### 18.2 What is supported

| Format | Cipher and key derivation | Check that the key is right |
|---|---|---|
| RAR 5 | AES-256-CBC, PBKDF2-HMAC-SHA256 with 2^n iterations (n from the header), file data and encrypted headers (`-hp`) | the 8-byte password check value of the encryption record |
| RAR 3/4 | AES-128-CBC, the RAR key schedule (SHA-1, 0x40000 rounds over password in UTF-16LE and the 8-byte salt), file data and encrypted headers | none in the format: the first decrypted bytes must be recognised as a known file type (`detect::sniff`) |
| 7z | AES-256-CBC (coder 06F10701), SHA-256 key derivation with 2^n rounds, file data and encrypted headers (`-mhe`) | none in the format: the decoded start must be recognised (`detect::sniff`; for compressed data the coder's own checks and the CRC of the first block) |

Cost limit: the key derivation of one file runs once per archive and is cached by (password, salt,
iteration count). An iteration count above 2^22 (RAR 5, 7z) is refused by name: a hostile archive must
not be able to hold a CPU for minutes. RAR 3/4's count is fixed (0x40000).

Random access: the AES-CBC layer (`vfs::crypt::CbcRead`) decrypts any range from the ciphertext block
before it, so seeking inside an encrypted stored file costs one extra block. A compressed and
encrypted file is decrypted into the existing sequential decoders (the RAR LZ and PPMd decoders, the
LZMA decoder), which read through the same layer.

### 18.3 Outcomes the player shows

- a candidate worked: the film plays (nothing in the stream info says it was encrypted or which key opened it);
- no candidate offered: "The release is encrypted and the indexer offered no password.";
- candidates offered but none fits: "The release is encrypted and the password the indexer offered does
  not open it.";
- a format variant not supported (other encryption versions, an iteration count above the limit): refused
  by name as before.

### 18.4 Tests

- AES-CBC against the NIST SP 800-38A vectors, any-offset reads against whole reads (`vfs::crypt`).
- Each format against independent software in a throwaway container: archives made by the vendors' own
  tools where available (RAR from RARLAB's `rar`, 7z from `7zz`) or, for RAR, 7-Zip as the oracle that
  extracts them with the password; every extracted byte equals the original, for a stored and a
  compressed file, a split set, a wrong password, and encrypted headers.
- Never-panic tests on cut and bit-flipped encrypted archives; the iteration limit.
- End to end: an NZB with `<meta type="password">` and one with `{{key}}` in the title play through the
  HLS routes; a wrong key and a missing key give the messages above; the key does not appear in any API
  answer, log line or `Debug` output.

### 18.5 A password typed in the player

The indexer does not always know the key. A session that ends in `needs_password` or `wrong_password` keeps
its parsed NZB and says `unlockable`; the failure card then asks for the password, and
`POST /stream/{id}/password` prepares the release again with it in place of what was offered, which has
already failed. The page keeps polling meanwhile, or the reaper would take the session while the user types.
Ten tries per stream, because each costs a key derivation on the server (up to 2^22 rounds), and one at a time:
the first takes the NZB, so a second gets 409 until the first has answered. The password is a
`nzb::Password` like an offered one: `Debug` shows nothing, it is never logged or returned, the AI API
never sees it, and it is stored only sealed. It counts once it has opened the release: then it goes with the
NZB if that is saved later, and into the entry if the NZB was saved earlier, so an entry stops asking the
first time the right password is typed. A wrong guess reaches neither.

### 18.5.1 Not done

A list of common passwords, RAR 5 archives with a different encryption
version, unrar's AES-256 "filename encryption only" variants beyond what the fixtures cover,
multi-volume 7z, and any other cipher.

### 18.6 As built (7z, 2026-10-30)

`vfs::sevenzcrypt` (the 7zAES properties, the key derivation, a cache of derived keys) and the AES coder in
`vfs::sevenz`: `read_archive(src, passwords)` decodes an encrypted header with the first offered password whose
output matches the folder's CRC; `Archive::open(index, src, key)` reads an encrypted file through
`vfs::crypt::CbcRead` (stored: random access, a seek costs one extra block; compressed: the LZMA/LZMA2/BCJ/Delta
decoders read the decrypted stream) and `release::from_sevenz` picks the key per file and returns
`NeedsPassword` or `WrongPassword`.

- **Supported:** AES-256-CBC with 7-Zip's SHA-256 key derivation, 2^n rounds with n up to 22 (7-Zip writes 19), the
  plain form (exponent 0x3F) as a unit-tested path, salt and IV of any size 7z allows, UTF-16LE passwords including
  non-ASCII ones; encrypted headers (`-mhe=on`); stored, LZMA, LZMA2, BCJ and Delta behind the AES coder; split
  volumes. A header with a larger exponent is refused by name ("encrypted archive with a key derivation above 2^22
  rounds"); so are encryption behind a compressor and an encrypted header without a CRC.
- **Picking the key:** 7z stores no check value. An encrypted header is accepted when its decoded bytes match the
  folder's CRC; a data key when the decrypted start of the file is a known file type (`detect::sniff`), so a
  recognised signature is what tells a right key from noise (an LZMA stream over noise fails to decode, which also
  counts as a wrong key). An encrypted file that is not a known type (a `.txt`) cannot confirm a key; if no media
  file is found and some encrypted file stayed unconfirmed, the release answers `WrongPassword`.
- **Verified against 7-Zip 24.09** (the tool that wrote the fixtures, in a throwaway container): sixteen
  fixtures in `tests/fixtures/7z-enc` (stored, LZMA2, solid, BCJ and Delta chains, encrypted headers with stored and
  compressed data, the Matroska fixture stored, compressed, with an encrypted header and in five volumes, a
  non-ASCII password). Every extracted file equals the original byte for byte, every listing equals
  `7zz l -slt`; a wrong or missing password gives `WrongPassword` / `NeedsPassword`, the right one last of several
  works, cut and bit-flipped archives never panic; a crafted exponent above 22 is refused (the checksums are fixed up
  in the test); no password appears in an error, `Debug` or log text.
- **Key derivation time at 2^19 rounds:** 42 ms in a release build on the test machine (SHA-256 with hardware
  support). The dev-profile tests build `sha2` and `aes` with optimisation.
- **Not done / not verified:** 7-Zip never writes the plain key form (exponent 0x3F) or a salt, so those are checked
  against the format description in unit tests, not against an archive; a file in the middle of a solid compressed
  block stays unsupported as before; a compressed file's data CRC is not checked while streaming; multi-candidate
  attempts re-derive nothing (keys are cached) but each wrong candidate costs one head read of the archive; BCJ2 and
  PPMd (also in encrypted form) are refused as before; archives made by tools other than 7-Zip (py7zr, p7zip 16) were
  not tried.

### 18.7 As built (RAR, 2026-10-30)

Written 2026-10-30 after the RAR part was built (7z is separate).

**Supported.** RAR 5 (AES-256-CBC, PBKDF2-HMAC-SHA256, encryption version 0) and RAR 3/4 (AES-128-CBC with
the SHA-1 key schedule): file data encrypted (`-p`), headers encrypted as well (`-hp`), stored and
compressed members, split sets, a password with non-ASCII letters (UTF-8 for RAR 5, UTF-16LE for RAR 3/4).
`rar::read_volume_with` reads encrypted headers with the offered passwords, `rar::choose_password` settles
the password of a set with plain headers, `vfs::rarcrypt` derives and caches the keys, and
`release::from_rar` returns `NeedsPassword` / `WrongPassword`.

**How a password is told from a wrong one.** RAR 5: the 8-byte password check value of the encryption record
(derived by the same PBKDF2 chain, 32 iterations further, XOR-folded) and its 4-byte SHA-256 checksum; if an
archive has none, the CRC32 of the next decrypted header. RAR 3/4 has no check value: with encrypted headers
the CRC16 of the first decrypted header decides; with plain headers the start of an encrypted file is read
through the real reader (the LZ/PPMd decoder included) and must be a known file type, or a stored file of at
most 4 MiB must match its CRC32.

**A finding the spec did not have.** A split encrypted file is one CBC stream cut at arbitrary bytes
(pieces are not multiples of 16), every piece's header carrying the same salt and IV: the pieces are joined
and decrypted as one stream, not piece by piece. The padding of the last block is cut off a stored file;
data that is not whole AES blocks is corrupt.

**Verified.** Twelve archive sets made by RARLAB's own `rar` (7.23 for RAR 5, 6.24 for RAR 4, hashes in
`tests/fixtures/rar-enc/README.md`): every one decrypts to the bytes of the original files, which Debian's
`unrar` 6.21 reproduces independently; a wrong password and no password give the two outcomes; the right
password is found among several; stored data reads correctly at any offset; cut and bit-flipped archives
never panic or hang; an iteration count above 2^22 and an unknown encryption version are refused by name; the
NZB path (password in the NZB head, several candidates) plays the film for RAR 5 and RAR 4 and says which
outcome applies when it cannot. 7-Zip could not be the oracle (Alpine's build has no RAR codec). Key
derivation measured in a release build: RAR 5 at 2^15 iterations (WinRAR's default) 14 ms; RAR 3/4 (fixed
0x40000 rounds) 9 ms; the cap 2^22 is 128 times the first, about 1.8 s by extrapolation (not measured).
Keys derive lazily on the blocking pool when a volume is first read, once per (password, salt, iterations).

**Not verified or not done.** The RAR 5 keyed ("tweaked") CRC32 and BLAKE2 checks of encrypted files are not
computed (the stored value is not the CRC of the data); a damaged byte inside encrypted data therefore shows
as garbage, not as a checksum error. Every archive came from `rar` on the test files; no real posted release
was available. A RAR 5 archive without a password check value and with plain headers is judged by the
file-type test only (no fixture: `rar` always writes the value); the same path is exercised for RAR 4.
Solid encrypted archives stay refused ("solid archive"). RAR 3/4 derivations cost up to some hundred
milliseconds in an unoptimised build; a split RAR 4 set derives once per salt (the fixtures share one).

## 19. Showing where a stream is (written before the code)

The watch page told the phase name and nothing else: a stream that sat on "Looking at the files on
Usenet" for a minute could be working through 200 RAR volumes or be waiting for a provider that
stopped answering, and what the file is only showed up once it could play. The viewer should see where
a stream is stuck and what the file is, from the first second.

**One list of steps, from the click to the first picture.** The four server phases, then the browser
check, the first segment and the first picture. It stays up on failure with the step that failed
marked, so "cannot be streamed" says where it stopped. Once the film can play it folds away under
"How the stream started".

**`StreamInfo.progress`, on every answer of `GET /stream/{id}`:**

- `elapsed_ms` and `timeline`: how long each step took and how long the current one has been running.
- `work`: what the current step is doing, `{what, done, total}`. `what` is `files` (first article of
  each file), `volumes` (RAR headers, one read per volume), `password` (a key derivation or a trial,
  no count), `contents` (first bytes of each member of an archive), `articles` (the `STAT` sample),
  `speed` (the test download, no count), `index` (the container's index, counted in `bytes_read`).
  `remembered` says the start used what an earlier one of a saved release learned
  (docs/specs/nzb-library.md): those steps pass in moments, and the speed shown is the one measured then.
- `bytes_read`: bytes taken from the media file, so "Reading the video" visibly moves or does not.
- `quiet_ms`: since anything moved. This is the figure that tells slow from stuck.
- `nzb`, `file`, `checked`: what is known so far, each set when its step ends, also on a stream that
  later fails.
- `segments_built`, `segments_failed`, `segments_building`, `last_build_ms`: the first segment is
  where a stream that passed everything can still hang.
- `on_disk` (2026-12-22): `all`, `part` or `none` of the release's articles (repair files aside) are
  read from an offline copy on this server (docs/specs/nzb-library.md); absent until the NZB is known.
  Looked at when the NZB arrives and again when the stream is ready, so a copy removed or finished
  while the film plays is not noticed. With `all` the page names this server instead of Usenet and
  leaves out the providers and the download speed, which say nothing about such a stream. The Streams
  page shows the same per stream.
- `providers`: per provider the connections in use against the cap and the breaker state. A pool's
  last error text stays out (users get no error details); the AI API has it.

`file` is `{container, packing, compressed, encrypted, size, posted_files}`: `container` is the kind
the first bytes showed (`ebml`, `mp4`, `ts`, `avi`, `flv`), `packing` is `file`, `split`, `rar` or
`7z`. A compressed archive is decoded in sequence, so it is the reason seeking is slow; that is why it
is shown.

**Names.** `StreamInfo.file_name` carries the name of the media file as soon as it is known, for the
owner. `progress` itself holds no name, which keeps §13 simple: the AI API takes `work`, `quiet_ms`
and `bytes_read` from it, and the packing fields in its release summary. The internal failure
`detail` stays out of the normal API, as before; the page shows the fixed code.

**Polling.** Every 500 ms while preparing, 1 s until the film can play, then 5 s. The answer costs a
few locks and the provider snapshot, which is what the AI API already reads.

**Rejected.** A server-sent stream of events: polling already runs for the idle reaper, and one more
answer field is cheaper than a second channel. Counting per-article progress in the fetcher: it is
shared by all sessions, so its counters cannot say which stream they belong to; only
`articles_in_flight` comes from there, labelled as the server's. Reading hls.js events: the engine is
private to the Video.js adapter, and the server's segment counters and the store's `canPlay` tell the
same story without reaching into it.

### 19.1 As built (2026-10-31)

Verified with `docs/specs/streaming-probe/steps.cjs` in real Chromium against the demo server: all
seven steps appear, the real player reaches the first picture, the steps fold away and every one reads
done, the container, codecs and tracks show, a 390 px page does not scroll sideways, no Content
Security Policy violation.

That run found what the mocked tests could not: the first picture arrives between two polls, so the
page still said "0 built" with the first-segment step running. A picture now counts as proof of a
segment, and the page asks the server again the moment the film can play.

`Session::diag` holds the guards of `timeline` and the summaries until its struct literal ends, so
`info()`, which now takes those locks, must run before that literal; inside it, it deadlocks.

`bytes_read` counts what the demuxer and the segmenter asked of the file, so re-reads count twice: it
shows movement, not the size of what was downloaded. `segments_built` counts each segment per audio
track, so it can exceed the film's segment count.

Not verified: a real provider with a real RAR set (volumes, compressed and encrypted flags are tested
on fixtures and the mock server only), and the stuck note in a browser against a really dead provider
(tested on the model and the page with mocked answers).

## 20. Downloading the video (written before the code)

A viewer may want to keep what they are streaming. The watch page gets a Download video link once the
stream is ready, also when this browser cannot play the film.

**What is sent.** The media file as it was posted: unpacked, decrypted and joined, not remuxed and not
converted. The fMP4 segments only exist for one audio choice at a time and drop the tracks a browser
cannot use, while the file has them all. `Session::download` hands out the file behind the stream, so
no second release is assembled, no second grab is spent and no temporary file is written. A compressed
archive gets its own decoder (`ReadAt::own_reader`), because the player and a download at different
places would otherwise restart the one decoder from the start of the film on every turn.

**Route.** `GET /api/v1/stream/{id}/download`, the owner only like every stream route.
`application/octet-stream`, so it is not gzipped and no browser opens it inline, with `Content-Disposition:
attachment`, `Content-Length`, `Accept-Ranges`, and `ETag`. It answers `Range` as in §9.3, and `If-Range` so a
browser can resume. 409 until the stream is ready. Read 4 MiB at a time, pulled by the client, so a
slow client holds at most one chunk per download; a chunk is big enough to ask for many articles at
once, which the player's readahead window cannot be relied on for: the player moves it around.

**The name.** The release title from the indexer, with the extension of the file inside; obfuscated
posts have useless file names. Without a title, the file's name. Without a usable extension, the
container's. Only `search::file_name`'s safe characters reach the header. The name goes to the owner in
that one header and nowhere else (the anonymity rule): the logged path holds the session id, the logs
and the AI API hold counts.

**A finished download is complete.** Playback zero-fills what cannot be had (§7). A download must not:
the browser would report success on a film with holes, and during a provider outage every remaining
article would turn into zeros at full speed. So when any gap appears, the response is cut. The declared
length is not reached, the browser reports a failed download, and the page says why
(`StreamInfo.download_stopped`) while it is open. A gap the player hits while a download runs cuts it too:
the counters are per file, not per reader, and the download would most likely hit the same one. Rejected:
carrying on and counting (a hole nobody sees), and retrying inside the route (the fetcher has already
tried every provider). For a release with articles that are really gone, Save NZB hands it to a
downloader that can repair it.

**Lifetime.** The download keeps its session alive by touching it per chunk, so a download paused for
longer than the idle time ends with the session. Leaving the page must not break a download the browser
is showing as running, so a `DELETE` during a download only marks the session as leaving: it answers 204,
stays registered until the last download ends, and is then reaped. Such a session counts toward the
server's limit and not the user's, so the user can go on to the next film. It takes a request on the
session to bring it back (reloading the page). Stopping streams for good (settings changed, shutdown) ends
downloads too: a graceful shutdown waits for every response.

Credentials are rechecked between chunks at the event stream's interval with the same `still_valid` and
`stream_outlived`, so signing out ends a download. For a proxy user that means 15 minutes, after which a
browser can resume through the proxy. Two downloads at a time per session (a resume can overlap its dead
predecessor), then `429 download_limit`: a download manager's many ranges would compete with the player.

The download and the player share the provider's connections. Nothing holds the download back for the
player's sake; that is the user's own choice, and a slow film is what the page's stall note is for.

**A file that cannot be streamed** is downloaded from the file list (§22): the failure card has Browse files
once the release was read, and every row has Download. `GET /stream/{id}/files/{n}/download` shares this
section's rules: an attachment, `Range` understood, the same two download slots, cut at a gap, the name only
in `Content-Disposition`. It takes the name of the file itself, since a release can hold many.

### 20.1 As built (2026-11-01)

Verified with `docs/specs/streaming-probe/download.cjs` in real Chromium against the demo server: the
browser saves `Demo.Film.2020.1080p.WEB.AV1-DUAL.mkv`, the page stays and the film plays on, the bytes
are the Matroska file the route sends, no Content Security Policy violation. `tests/stream_api.rs` covers
whole file, ranges, `If-Range`, the owner check, a body cut at a gap on a mock news server, and that the AI
API shows counts and no name.

Not verified: a real provider or a real film of many gigabytes, speed beside a running player, a browser's
resume after a broken connection (the server side of it is tested), and iPhone Safari or the installed
app. `Kind` cannot tell WebM from Matroska, so a file without an extension of its own is named `.mkv`.

## 21. Converting AC-3 sound for the browser (written before the code)

Chrome and Firefox have no AC-3 decoder, and AC-3 is the only track of most DVD and Blu-ray
releases, so those films played without sound ("No sound: this browser cannot decode Dolby Digital
(AC-3)"). The server now decodes such a track and hands the browser lossless FLAC. Reverses "audio
copy only" of §1 for AC-3 (and, in §23, MP3); this is the v1.1 item of §5, without E-AC-3 and DTS, which still cannot
be played where the browser lacks them.

### 21.1 Decisions

- **A second track, not a replacement.** `Stream` lists the backend's tracks, then one extra track
  per AC-3 track (`StreamAudio.converted_from` names its source). Playlists, init segments,
  `?audio=N`, the segment cache and the player's audio switch treat it like any other, so nothing
  downstream learned a new word. Edge and Safari keep the real thing: the page asks the browser
  about both forms and shows one (§12.2).
- **FLAC.** Every browser in question decodes it from fMP4, and it needs no psychoacoustic encoder.
  One AC-3 frame becomes one FLAC frame of 1536 samples, so the fragment's durations, flags and base
  time stay as they were; only the sample data and the sample entry change. It takes more bandwidth
  than AC-3: about half of raw 16-bit PCM, so 2 to 3 Mbit/s for 5.1 against 448 to 640 kbit/s.
  Rejected: Opus or AAC output (a whole lossy encoder, and a second generation of loss), downmixing
  to stereo on the server (the browser does that when it has to).
- **All channels stay**, in FLAC's order (L R C LFE Ls Rs). The layout of the output is the file's:
  a frame in another layout (a stereo trailer in a 5.1 film) is mixed into it, what has no channel
  folded into the front at -3 dB and the low frequencies left out.
- **No setting.** A segment costs milliseconds of one core, far from the XviD conversion of §17, and
  only runs for a browser that asked for the track.
- **`dynrng` is applied, `dialnorm` is not**, as ffmpeg does by default: the film stays as loud as
  the same file played elsewhere.

### 21.2 Decoder

`src/codec/ac3`, written from ATSC A/52:2012 (tables generated from the standard's text): CRCs, bit
stream info, audio blocks, exponents, parametric bit allocation with delta allocation, mantissas with
grouping and dither, coupling with phase flags, rematrixing, dynamic range, long and short transforms.
No unsafe code. All indexing is on fixed arrays with validated or masked indices.

- A frame that fails a CRC or breaks the syntax gives an error, and becomes silence of its length.
- `bsid` above 8 (the half-rate forms and E-AC-3) is refused as not AC-3.
- Dither follows §7.3.4 of the standard: uniform in ±0.707, separately per channel after coupling.
- Delta bit allocation counts from the channel's first band. The standard's pseudo code writes 0,
  which differs for the coupling channel only; ffmpeg counts from the first band and 20 years of
  real streams have run through it, so its reading stands.

`src/codec/flac.rs` encodes 16-bit frames: constant or fixed predictor orders 0 to 4, partitioned
Rice codes (partition orders 0 to 4), mid/side for stereo. No LPC: it would save 10 to 15 % for much
more code. `src/remux/audioconv.rs` joins the two.

### 21.3 Overlap across segments

AC-3 frames stand alone except for the last half block of the frame before, which overlaps into the
first block. Decoding a segment from its own frames alone would fade in over 5 ms at each boundary:
an audible tick every few seconds. So a converted segment first decodes the last frame of the
segment before. `Stream` keeps that frame for the last 8 segments, so playing straight through
reads nothing twice; after a seek the segment before is read once. If it cannot be read (a gap) the
overlap is left out. A converted segment is the same bytes whichever way the viewer got there.

AVI's chunks can cut frames anywhere. When most samples of a fragment are not one whole frame each,
the fragment is joined and cut again at the sync words. A frame cut by the segment boundary is
lost (at most 32 ms every few seconds); only AVIs muxed that way are affected.

### 21.4 Verification

- `tests/fixtures/ac3`: 8 generated streams with ffmpeg 8.1's decoded PCM; `committed_streams_sound_like_ffmpeg`
  allows 2/32768. `testgen.rs` writes random valid frames (every channel mode, LFE, short blocks,
  coupling, phase, rematrixing, delta allocation, skip fields, all exponent strategies), because no
  common encoder uses most of these and real films do. The recipe in the probe README compares
  240 streams. Dither is off in them, being random in both decoders.
- Two ffmpeg behaviours are kept out of the comparison, both where it departs from the standard
  and neither reachable by a well-formed film: it applies the two `dynrng` values of dual mono to the
  opposite channels, and it mixes its overlap around the first time channels differ in block length.
- `random_frames_never_panic`: damaged frames, past the CRC check.
- `docs/specs/streaming-probe/ac3.cjs`: a real Chromium plays an AV1 + 5.1 AC-3 film from the search
  page to sound, seeks, and sound goes on.
- Firefox 157 cannot play in a container without a sound device, so the same converted film went
  through its `decodeAudioData`: six channels at 48 kHz, each with signal, and its Media Source
  accepts `flac` beside AV1. Not tried: Firefox playing it through a real sound device, Edge and Safari
  choosing the real AC-3 track, a real film with short blocks or coupling.

## 22. Browsing the files of a release (written before the code)

A release that holds no video the player can open used to end as "The release has no video this player
can open." Often it is not a failure: a book, a set of pictures, a soundtrack. And a release with
several videos always played the biggest, whatever the user wanted. Now the stream page can show
what the release holds, as a file browser. The user picks a video to play, opens a picture or an
EPUB in the page, and sees every other file listed without being able to open it.

### 22.1 Decisions

| Topic | Decision |
|---|---|
| When it shows | A release with no playable video goes to the phase `browse` instead of `failed`. A `failed` or `ready` stream whose release was read can go there too (`POST /stream/{id}/browse`): "Browse files" on the failure card, "Files" on the player page. Failures keep their codes; the AI API still sees them. |
| What is listed | Every file the release holds: members of RAR and 7z archives under the path they have inside, split pieces joined as one file, loose files as posted. The volumes of an archive and the pieces of a split file are not rows of their own (they are the archive and the file). PAR2 files are listed. Names come from the post (subject, yEnc header) or the archive, never trusted for what a file *is*. |
| What a file is | `video` (a container the streamer can open: Matroska, MP4/MOV, TS, AVI, FLV, by its first bytes), `image` (PNG, JPEG, GIF, WebP, BMP, AVIF and SVG, by their first bytes; an SVG is told by its root element behind the XML declaration, comments and DOCTYPE, and a file named `.svg` whose first kilobyte shows nothing is tried anyway), `epub` (a ZIP named `.epub`, whose `mimetype` entry says `application/epub+zip`; checked when it is opened), `other`. The extension decides only for files that are not downloaded to look at (see below), and the open step checks the bytes again. |
| Actions | `video`: Play. `image`: view. `epub`: read. Every row, `other` too: Download (§20). HEIC and ICO are `other`: no browser but Safari shows the one, none needs the other here. An AVIF starts like an MP4, so a picture is looked for before a video. SVG can carry script, which a browser runs only when the SVG is a page: it is shown in an `<img>` (which runs none and loads nothing) and served with `Content-Disposition: attachment`, so its address opened by hand downloads it. |
| Cost of listing | Nothing beyond what finding the video cost, plus the first article of the files that §16 skips by name (`.jpg`, `.png`, `.txt`, `.nfo`, …), and only when one of them is opened. Their rows show the size the post states (encoded size, marked as approximate), classified by extension. |
| Limits | 5 000 rows are sent; more is reported as `truncated` (a release is looked into up to 2 000 files, 200 per 7z archive). A picture larger than 32 MiB is not opened (it is read into memory whole); a book larger than 256 MiB, or 64 MiB inside a compressed archive (which is unpacked from its start to reach the end of the ZIP), is not opened either. One EPUB chapter is read up to 4 MiB inflated, a picture of a book up to 32 MiB. Reading a picture or a part of a book gets 60 s. At most 3 are read at once for the whole server. |
| Saving | "Save NZB" works in the `browse` phase like on a film: the NZB goes to the library (docs/specs/nzb-library.md) whether or not it holds a video. Opening the entry again starts a stream of it, which reads the release (nothing is remembered for a start without a video) and shows the same list with the same actions; the library's "Watch" opens it like any other entry. |
| One stream | Browsing, playing and viewing are all the same session: the per-user limit of one stream is unchanged, and viewing keeps the session alive like polling does. |
| Privacy | As §13: file names are sent to the owner of the session on `GET /stream/{id}/files` only. They are not logged, not in the request log, not in the history, not in `/ai/streams*`, which gets `browse`: the number of videos, pictures, books and other files, whether the list was cut, and how many pictures and book parts were handed out. Names lose control and direction-changing characters (a name must not make `gnp.exe` read as `exe.png`) and stop at 1 024 characters. |

### 22.2 Phases

```
fetching_nzb → probing → (checking → opening → ready)         a video was found
                       ↘ browse                                no video
browse ──play(n)──▶ checking → opening → ready                 back to browse with a notice if it fails
ready / failed ──browse──▶ browse
```

`browse` carries an optional `notice`: the failure of the last file the user tried to play, shown above
the list. `GET /stream/{id}` has `browsable: true` once the release has been read (every phase after
`probing` that still has its listing).

### 22.3 API

All under `/api/v1/stream/{id}`, owner only, cookie or key like the other media routes.

| Route | Answer |
|---|---|
| `GET /files` | `{ entries: [{ id, name, size, size_exact, kind, parts, packing, encrypted }], truncated }`. `kind` is `video`, `image`, `epub` or `other`. 409 `not_ready` while the release is still read. |
| `POST /files/{n}/play` | Starts opening video `n` and answers the stream info. 400 if `n` is not a video. |
| `POST /browse` | Back to the listing. 409 if there is none yet, 429 if the user has another stream. |
| `GET /files/{n}/image` | The bytes, `Range` understood, `Content-Type` from the bytes, `nosniff` (and the page's CSP, as every answer). 415 if the bytes are not a picture, 413 over the limit, 502 if the providers lack part of it (a half picture is never served), 504 if it took too long. |
| `GET /files/{n}/epub` | `{ title, authors, language, chapters: [{ index, title }] }` from the package file and the table of contents. |
| `GET /files/{n}/epub/chapters/{c}` | `{ title, blocks }`, see 22.4. |
| `GET /files/{n}/epub/resources/{r}` | An image of the book (`r` indexes the manifest), served like `/image`. |

### 22.4 EPUB

Read with a ZIP reader of our own (`src/vfs/zip.rs`: central directory at the end of the file, stored
and deflate entries, CRC checked, ZIP64, encryption and multi-disk refused) so only the pieces that are
asked for are fetched. The book is **never shown as the publisher wrote it**: no HTML reaches the
browser, no CSS, no script, no link target. The server turns a chapter into a flat list of blocks the
page draws itself:

- `blocks[]`: `{ kind: "p" | "h1".."h6" | "quote" | "li" | "pre" | "hr" | "image", runs, depth, marker, resource, alt }`.
  `runs` are `{ text, bold, italic, code, sup, sub }`. `li` carries its marker (`•` or `3.`) and depth,
  `quote` its depth, `image` the manifest index of its picture. Table rows become one paragraph with
  the cells joined by ` | `. Links keep their text and lose their target.
- Elements outside the list (`script`, `style`, `svg` but for the `image` inside it, `iframe`, forms,
  `object`) are skipped with their content. DOCTYPE and entities are never expanded; the common HTML
  entities are mapped by a fixed table.
- A chapter is limited to 4 MiB inflated, 20 000 blocks and 2 MiB of text; the rest is cut and marked
  (`cut: true`). Image resources are limited to 32 MiB and must be a picture by its bytes (the formats above, SVG included).
- Paths in the package are percent-decoded and normalised; one that leaves the book is ignored.
- The table of contents comes from the EPUB 3 navigation document, else the NCX; without either the
  spine order is the contents and titles are "Chapter N".

### 22.5 Tests

- Rust: a release of only a book, pictures, a text and a repair file goes to `browse` and lists them
  in order (`vfs::release`, `stream::session`, `tests/stream_api.rs`); files skipped by name are opened
  by probing; a picture with a missing article is never served half; the ZIP reader on hand-built
  archives and on damaged ones (every cut and every flipped byte: no panic), limits, bad offsets, CRC,
  ZIP64 and encryption refused; the EPUB reader on a generated book with a navigation document, one
  with an NCX and one with neither, paths that leave the book, a chapter over the limit; the chapter
  converter on scripts, forms, links, svg pictures, entities and a DOCTYPE with an entity (never
  expanded), sloppy markup, tables and size limits; the routes (owner only, ranges, types, no names in
  the AI API); picking a video from the list, a pick that fails goes back to the list with the reason.
- Web: the browser lists folders and rows by kind, `other` rows have no action, Play starts a stream,
  the image viewer steps through pictures, the reader steps through chapters, a notice shows above the
  list, the player page gets its "Files" button.
- Real Chromium: a probe plays a video from the list, views a picture and reads a book.

## 23. Converting MP3 sound for the browser (written before the code)

Some browsers cannot decode MP3 inside fragmented MP4 (`mp4a.6B`), and the player said "No sound:
this browser cannot decode MP3." for every XviD AVI, FLV and old MKV, where MP3 is the usual sound.
The server now decodes such a track and hands the browser FLAC, the way §21 does for AC-3.

### 23.1 Decisions

- **The §21 mechanism, unchanged.** An MP3 track gets one extra track after the backend's, with
  `converted_from` naming it; the page asks the browser about both and plays the one it can (§12.2),
  so a browser with MP3 keeps the real thing, byte for byte. Nothing in playlists, init segments,
  `?audio=N` or the segment cache learned anything new.
- **One MP3 frame becomes one FLAC frame of the same length**: 1152 samples for MPEG-1 (32, 44.1 and
  48 kHz), 576 for MPEG-2 and 2.5 (16, 22.05, 24 and 8 kHz). Durations, flags and base time stay as
  the container had them. `src/codec/flac.rs` now writes frames of 576, 1152 or 1536 samples and the
  rates 8, 16, 22.05 and 24 kHz besides 32, 44.1 and 48. **11.025 and 12 kHz** (MPEG-2.5) have no
  FLAC rate code of their own and are left as they are: no converted track, the old message.
- **Channels** are the track's: mono or stereo. A frame of the other kind (a mono frame in a stereo
  track) is spread to both or averaged. A frame of another rate or length than the track's, or one
  that cannot be decoded, is silence of its length.
- **No setting**, for the reason in §21.1: a segment costs milliseconds of one core.

### 23.2 Decoder

`src/codec/mp3`, layer III only (layers I and II are not what `A_MPEG/L3` holds), written from
ISO/IEC 11172-3 and 13818-3: header, side information, bit reservoir, scale factors (MPEG-1 with
`scfsi`, MPEG-2 with its partition tables, intensity stereo included), Huffman tables 0 to 33,
requantisation, mid/side and intensity stereo, short, start and stop blocks, antialiasing, inverse
MDCT with overlap, frequency inversion, the polyphase filterbank. The transforms are the defining
sums, not fast algorithms: a few hundred thousand multiplications per frame, which is milliseconds.
No unsafe code; every index from the stream is checked where it is read, and a frame that breaks
the syntax is an error. `tables.rs` holds the standard's tables, copied from the puremp3 crate
(MIT OR CC0-1.0, used under CC0) after two corrections: that crate's MPEG-2 band rows were the
MPEG-1 rows repeated, and its scale factor sharing runs the wrong way, so its decoding logic was
not used.

- **Bit reservoir.** A frame's main data starts up to 511 bytes before its own bytes, in earlier
  frames. A frame whose reservoir is short (the first frames after a jump) is an error and becomes
  silence; its bytes still go into the reservoir for the next.
- **Short blocks at 8 kHz** have their first Huffman region end after three short bands (72 lines),
  not 36 as at every other rate.
- **Mixed blocks** are supported except at 8 kHz, where they are refused (silence), since the
  files that use them are rare and the one rate that needs special bands rarer.
- **Last intensity band.** The last band has no scale factor and takes its predecessor's position
  (the same window's in short blocks), as the standard and ffmpeg do.

### 23.3 What a segment needs from the one before

An MP3 frame is not standing alone: its main data may lie in the previous frames (the reservoir,
up to 511 bytes: at 8 kbit/s that is 20 frames), its transform overlaps the previous granule, and
the filterbank keeps 15 slots of history. So a converted segment first decodes the last
`LEAD_FRAMES` (24) frames of the segment before and drops their sound; `Stream` keeps those frames
for the last 8 segments like the single AC-3 frame of §21.3 (AC-3 uses only the last of them). The
result is the same bytes whichever way the viewer got there, and bit for bit what converting the
whole stream gives (`a_fragment_primed_with_the_frames_before_it_converts_like_the_whole_stream`).
Without them the first frame refers back to bytes nobody has and is silence.

AVI chunks can cut frames anywhere and FLV tags can hold several. The fragment (and the frames
before it) are joined and cut again at the headers, a header being believed only when the next
frame starts where this one ends, since header-like bits occur in data. Durations are then
counted in frames. A frame cut by the segment boundary is lost (26 ms every few seconds), as for
AC-3.

### 23.4 Verification

- `tests/fixtures/mp3`: 13 streams made with ffmpeg's libmp3lame (`gen.sh`: MPEG-1 at 32, 44.1 and 48
  kHz in joint, plain and mono, VBR and 320 kbit/s; MPEG-2 at 22.05, 24 and 16 kHz; MPEG-2.5 at
  8 kHz; and two with the intensity bit set in the headers of the joint stereo frames, which
  LAME never writes) and what ffmpeg 8.1.3 decodes from each. `it_decodes_like_ffmpeg` allows 2/32768
  (ffmpeg's float decoder and this one round the last bit differently). A second test checks the
  streams use long, start, short and stop blocks, mid/side and plain stereo, tables 16 and up and
  the reservoir, so that "matches" says something.
- The whole path: `writes_flac_files_for_ffmpeg` writes the converted frames of four streams as
  `.flac` files; ffmpeg's FLAC decoder reads them with the same number of samples and a difference
  of 1/32768 at most against ffmpeg decoding the MP3 itself (recipe in the probe README).
- `an_mp3_track_comes_with_a_flac_copy_that_lasts_as_long`: an AVI with MP3 gets its copy and the
  two last as long to within two frames.
- `garbage_never_panics`: damaged frames past the header.

### 23.5 Not verified

Intensity stereo of MPEG-2 (its right channel has other scale factor tables: the code follows the
standard, nothing could be made to exercise it), mixed blocks, free-format streams (refused),
layers I and II, Firefox or Chrome playing the converted track through a real sound device, a real
film's MP3 with an encoder other than LAME, and how many cores a long run of segments takes on a
slow server.

## 24. The place in a release, on every device

The position lives in the browser (§12.5) and, since this section, also on the server, so a film
stopped on the phone goes on from the same place on the TV.

- **Storage:** `stream_position` (actor, `resume_key`, seconds, time). The key is the same keyed digest
  the browser stores under, so the table holds no name. A position belongs to the principal that
  saved it, and each keeps its latest 1000.
- **API:** `GET` and `PUT /api/v1/positions/{key}`. `seconds = 0` means finished or started over.
  It stays a row, so that news reaches the other devices; an unknown key answers
  `{seconds: 0, updated_at: 0}` rather than 404.
- **Which one wins:** the later of the browser's and the server's. A server that does not answer
  within 2 s only loses the sharing; the film starts from the browser's own position.
- **How often:** the browser's copy every 5 s as before; the server's every 30 s of playing and at
  once on pause.

## 25. Image subtitles (PGS, VobSub)

Blu-ray (`S_HDMV/PGS`) and DVD (`S_VOBSUB`) subtitles are pictures, and HLS carries text only, so
they were not offered (§10). Many anime and disc releases have nothing else. OCR was rejected: heavy,
and wrong often enough to show nonsense.

- **Server:** `src/remux/imgsub.rs` decodes a track's blocks over one video segment (the same blocks
  the text tracks ride with, read with the video's clusters and kept by `text_kept`) into cues: a
  start, an end (absent: until the next cue; PGS ends a picture with an empty composition), the
  frame size the subtitle was drawn for, and pictures, each an 8-bit indexed PNG with transparency
  and its place. PGS: composition, palette (Y'CbCr → RGB, BT.709 above 576 lines, BT.601 below, as
  players do), objects over several fragments, epochs, crop. VobSub: the `.idx` codec private (size,
  16-colour palette), control sequences (start, stop, colours, alpha, area, field offsets),
  interlaced 2-bit run lengths. Every size is bounded (4096 per side, 8 Mi pixels, 2000 cues, 8 MB
  of PNG and 512 Mi decoded pixels per segment; pictures past the last are left out) and every read checked; damaged data yields fewer pictures, never a panic.
- **API:** `GET /api/v1/stream/{id}/pictures/{k}?at=<ms>`: the cues of the segment that holds `at`,
  with its span (`from_ms`, `to_ms`) and the pictures as `data:image/png` URLs (the CSP allows
  `img-src data:`). An answer that could not be built in time says `complete: false` with no cues;
  the player asks again after 3 s. `StreamReady.image_subtitles` lists the tracks (index, language,
  name, default, forced).
- **Player:** a "Subs" menu beside Audio (Off and each track; the file's default or forced track to
  start with). The overlay sits inside the skin, so it shows in full screen too, and places the
  pictures on a box with the film's shape, fitted and centred like the picture itself (container
  query units), by fractions of the subtitle's frame. It asks for the segment at the playing time and
  the one 5 s ahead, keeps the 12 nearest, and shows the last cue that started while it lasts.
- **Not done:** PGS in MPEG-TS/M2TS (§16 refuses graphics streams by name), DVB subtitles, MP4 image
  tracks, forced-only display, and casting them (a TV gets the HLS, which has no pictures).
- **Proof:** the PGS decoder runs on a track a real muxer wrote: `tests/fixtures/mkv/h264_aac_ac3_pgs.mkv`
  is the existing fixture with its text track replaced by what mkvmerge (mkvtoolnix, Alpine 3.24) made
  from a `.sup` (`gen_pgs.mjs`): a picture at 1.0 s, cleared at 3.5 s. The segmenter and the
  `/pictures` route are tested on it. The VobSub decoder is tested on SPU packets built by hand
  from the format's description, which caught a run-length bug.
- **Unverified:** a real Blu-ray rip's PGS (palette updates, several objects, cropping) and a real
  DVD's VobSub; the pictures' look in a browser (the overlay is tested for its placement only).

## 26. Converting DTS sound for the browser (written before the code)

No browser decodes DTS, and DTS (often as the core of DTS-HD Master Audio) is the only track of many
Blu-ray and some DVD releases, so those films play without sound. As §21 did for AC-3, the server
decodes the track and hands the browser FLAC. This section covers the decoder (`src/codec/dts`);
describing DTS tracks in the containers and the FLAC copy follow in a second step, with the §21
mechanism unchanged.

### 26.1 Decisions

- **The core only.** ETSI TS 102 114's core (DTS Coherent Acoustics) is decoded; everything after
  it in a frame is skipped: XCh (6.1), X96, XXCH, and the extension substream that carries XLL (DTS-HD
  Master Audio), XBR (High Resolution) and LBR. A DTS-HD MA or HRA track therefore sounds as its core:
  lossy, 5.1 at most, 48 kHz at most, which is what every DTS-HD stream carries for older players.
  A stream without a core (DTS Express, a lone substream) is refused. Rejected: an XLL decoder (a
  second, lossless codec of its own for a difference a browser's listener rarely hears).
- **Channels as the stream has them**, up to five full channels plus LFE (AMODE 0 to 9). The planes
  come in the stream's order with the LFE last, and the decoder names the speaker of each, as the AC-3
  decoder does, so the converter maps them to FLAC's order (L R C LFE Ls Rs). AMODE 10 to 15 (six
  to eight full channels, which the core cannot hold in its five primary channels) and the user
  defined modes are refused. Sum/difference coding (SUMF, SUMS and AMODE 3) is undone, so the
  output is left/right. No downmix: the browser does that when it has to.
- **Level.** Planes at nominal 1.0 for a full-scale 24-bit core sample (2^23), like the other
  decoders. Dynamic range coefficients (DYNF) and dialog normalisation are not applied, as ffmpeg
  does by default, so the film is as loud as the same file played elsewhere (generated frames that
  carry DYNF match ffmpeg, §26.5).
- **Sync forms.** The 16-bit big-endian form (0x7FFE8001) is what Matroska, MP4 and MPEG-TS carry.
  The 16-bit little-endian form (0xFE7F0180) is byte-swapped and decoded. The two 14-bit forms
  (0x1FFFE800 and 0xFF1F00E8) come from DTS audio CDs and WAV files, which none of the containers
  predatarr streams holds; they are refused rather than repacked.
- **Frames.** Normal frames of 256 to 4096 samples per channel and termination frames whose
  subframes add up to their NBLKS; a partial subsubframe (PSC not 0, only in the very last frame of a
  stream) is refused. VERNUM above 7 is refused: the standard tells decoders to mute such streams.
  Every core rate is decoded (48, 44.1, 32 kHz, their halves and quarters); which ones get a FLAC
  copy is the converter's business.
- **Two tables are missing from the standard.** D.10.1 (the 4096 ADPCM prediction coefficient
  vectors) and D.10.2 (the 1024 high frequency VQ vectors) say "Due to its extensive size, this table
  is not included here", in every version from 1.1.1 to 1.6.1, and etsi.org ships no attachment.
  Without them a subband with ADPCM prediction (PMODE 1) or high frequency VQ (VQSUB below SUBS) cannot
  be reconstructed. Until a source that may be used is found, such a frame is refused with its own
  error and becomes silence; the libraries that hold the tables (libdca, dcadec, ffmpeg) are GPL or
  LGPL, and recovering them from ffmpeg's decoder would be copying them.
- **A damaged frame gives an error, never noise.** The core has no CRC a decoder may use (HCRC,
  AHCRC, SICRC and OCRC are present only with CPF, and the standard says "the CRC value test shall
  not be applied"). What it has, and what is checked: the 38-bit extended sync word, FSIZE (96 to
  16384 bytes) and NBLKS ranges, the DSYNC word (0xFFFF) after every subframe or subsubframe, the
  ranges of every index (scale factors, bit allocation, joint scales, LFE scale), a block code that
  leaves no remainder, a joint intensity source that is a lower channel with more subbands, and no read
  past the frame. After an error the decoder forgets its history (filter bank, LFE, prediction), so
  the next frame starts clean.

### 26.2 Decoder

`src/codec/dts`, from ETSI TS 102 114 V1.6.1 §5 and Annexes C and D: bit stream header, primary
audio coding header (SEL, ADJ), subframes and subsubframes, side information (prediction modes and
their VQ indices, bit allocation through BHUFF, transient modes through THUFF, scale factors with the
6-bit and 7-bit tables and their Huffman books, joint intensity scales, the range coefficient),
the audio data (Huffman books A to G for 3 to 129 levels, block codes for 3 to 25 levels, plain
codes up to 26 bits, both step size tables), joint intensity, sum/difference, the 32-band synthesis
of C.3.6 with the perfect and non-perfect reconstruction filters, and the LFE interpolation of
C.3.7 by 64 and by 128.

- **Tables** are generated from the standard's text by `src/codec/dts/gen_tables.mjs`, run in a
  throwaway container, and checked as they are made: every Huffman book is a complete prefix code
  over exactly the levels its size promises, every FIR has its 512 coefficients and the symmetry of
  the printed table, every row index runs without a gap. Block codes are decoded by division
  (C.3.2), which makes their tables unnecessary.
- **Filter bank.** The polyphase form of C.3.6: per 32 output samples, a 16 x 16 cosine stage twice
  and 512 multiplications through the FIR, the cosine table computed once (`OnceLock`). Rejected: a
  fast DCT (a few hundred multiplications saved per block, for code nobody could check against the
  pseudo code).
- **No unsafe code.** Indexing is on fixed arrays with validated or masked indices; the buffers live
  in the decoder; a frame allocates only its output.

### 26.3 What a frame needs from the one before

The filter bank keeps 512 samples of history, the LFE interpolation up to 7 decimated samples (448
samples), and ADPCM prediction the last 4 subband samples of each subband when HFLAG says so. All of
it fits in one frame of 512 or more samples, so a converted segment will start by decoding the last
frame of the segment before and dropping its sound, exactly as §21.3 does for AC-3.

### 26.4 Verification plan

- `tests/fixtures/dts`: streams from ffmpeg 8.1's experimental `dca` encoder (stereo and 5.1 with
  LFE, 44.1 and 48 kHz, a few bit rates) and ffmpeg's decode of each, compared within 2/32768.
- ffmpeg's encoder uses few of the core's tools, so `testgen.rs` writes random valid frames that use
  the others: every Huffman and block code book, both scale factor tables and their Huffman books,
  transients, joint intensity, sum/difference, ASPF, both filter banks, both LFE factors, DYNF,
  termination frames, 44.1/48 kHz and their halves; ffmpeg decodes them too, within the same bound.
  ADPCM and high frequency VQ cannot be compared while their tables are missing.
- `random_frames_never_panic`: damaged frames into the decoder.
- Speed: decode time per frame of 5.1 at 48 kHz, in debug and release builds, against real time.

### 26.5 Results and what is left silent (phase 1, the decoder)

Measured 2026-11-03 against ffmpeg 8.1.3:

- 7 streams from ffmpeg's `dca` encoder (stereo and 5.0 and 5.1 with LFE, 44.1 and 48 kHz
  kbit/s: 768 and 1411) and 24 generated streams (`tests/fixtures/dts`, recipe in the probe README) decode to within
  2/32768 of ffmpeg's 16-bit output (`committed_streams_sound_like_ffmpeg`,
  `generated_streams_sound_like_ffmpeg`). 120 generated streams compared as 32-bit floats: 118 within
  1.4/32768, two at 2.1 and 2.5/32768 (both with the perfect reconstruction filter, whose 512 taps
  add float rounding; no sample is off by more than that).
- Three facts the comparison found, none printed in the standard:
  1. The synthesis output scale (`rScale` of C.3.6) is open. The printed tables give 1/(128 sqrt 2) of the
     level ffmpeg writes, on every channel, to four digits; `SYNTH_GAIN` restores it. The LFE, which has
     no filter bank, needs no factor.
  2. The 128-fold LFE column of D.8 is, in each block of 128 coefficients, read backwards within groups of
     four in its upper half (found from a stream whose only LFE energy sits in one sample). With the
     printed order the first 64 outputs of every 128 are right and the next 64 are 1 to 10 % off.
  3. ffmpeg applies SUMF and SUMS after the filter bank, the standard before it (C.3.5), so the two differ
     for the half second after a frame in which the flags change. Real streams do not change them; the
     generated ones keep them constant. The decoder follows the standard.
- Prediction and VQ. ffmpeg's encoder writes neither by default (`PMODE` 0 and `VQSUB` = `SUBS` in all
  7 streams); with `-dca_adpcm 1` it writes ADPCM in 18 of 19 frames of a stereo test tone, and those
  frames come out as `NeedsTable(Adpcm)`, that is silence. How much of a real film this leaves silent
  cannot be said from here: DTS encoders for DVD and Blu-ray use ADPCM wherever it gains, VQ for the
  highest bands at the lowest bit rates, so a film at 1509 kbit/s that never needs them may play
  entirely while one at 754 kbit/s is likely to lose most frames. Frames are never half-decoded: the
  whole frame is silence and the error is a distinct kind, so the converter can count them and the log can
  say "DTS needs table D.10.1". What lifts it: the two tables from a source that may be used (a
  clean-room transcription from the printed table in the published standard, which omits them, or a
  licence), put into `src/codec/dts/large_tables.rs`; nothing else changes. Until then the
  decoder ships without them.
- Speed: a frame of 5.1 at 48 kHz (512 samples, 10.7 ms of sound) takes 1.5 ms in a debug build on one
  core, 7 times faster than real time; release builds are faster still (not measured).
- Not verified: ADPCM and VQ (no tables), 32 and 16 kHz and the 22.05 and 24 kHz rates against a real
  stream (generated ones only), termination frames, CPF with real CRCs, the little-endian form against a real
  file (byte-swapped copies of ours), 6.1 and 7.1 channels (refused), a real DTS-HD MA or DVD stream.

### 26.6 Playing it (phase 2: containers, conversion, browser)

Decisions, in the order of the data:

- **Containers describe DTS tracks** so that `Stream` lists them: Matroska `A_DTS` and `A_DTS/LOSSLESS`
  (DTS-HD MA keeps its core in front of the extension in every block), MP4 `dtsc`, `dtsh`, `dtsl` and
  ffmpeg's form (`mp4a` with an `esds` of object type 0xA9, 0xAA, 0xAB), MPEG-TS stream types 0x82, 0x85,
  0x86, 0xA2 and private data with the DTS descriptor 0x7B, AVI format tag 0x2001. `dtse` (DTS Express, no
  core) and FLV are left out. The codec string of the original is `dtsc`, `dtsh` or `dtsl`: no browser answers
  yes to `audio/mp4; codecs="dtsc"` in Media Source, so the page (§12.2) always prefers the converted copy, and
  names the original "DTS" in a message ("DTS-HD Master Audio" for `dtsl`).
- **The sample entry** the stream builds for MKV, TS and AVI is a `dtsc`/`dtsl` entry with a `ddts` box
  (Annex E.2.2.3) read from the first core frame: rate, bit rate, FrameDuration, LFE, CoreLayout,
  CoreSize, ChannelLayout. The converter takes the frame length (512, 1024, 2048 or 4096) from that box;
  for an MP4 that has none it takes the first sample's duration. The channel count of a DTS sample entry
  is wrong in many files (ffmpeg's MP4 form says 1), so MP4 and AVI read channels and rate from the first
  frame's header.
- **Frames.** A container sample is a core frame, optionally followed by extension substreams (sync
  0x64582025, length from its header, Annex 7.5.2); the converter decodes the core and lets the rest
  lie. MPEG-TS access units are cut at the core sync words with the extension skipped by its length. AVI chunks
  that cut frames are joined and cut again, believing a core header only when the next one follows it.
- **FLAC lengths** 1024, 2048 and 4096 join 256 to 1536 in `flac.rs` (the header carries the length in
  16 bits, and every length divides by 16 for the Rice partitions).
- **The overlap.** A converted segment first decodes the frames of the segment before it. The filter bank
  keeps 512 samples and the LFE interpolation up to 512, so one frame of 512 samples or more brings the
  decoder to exactly the state it would be in; `dts_lead` asks for `ceil(512 / block) + 1` frames (2 for
  the usual 512-sample frames, 3 for 256, 2 for 1024 to 4096). `a_dts_fragment_primed_with_the_frames_before_it_converts_like_the_whole_stream`
  shows one frame of lead gives bytes identical to converting from the start, and none does not.
  ADPCM history would add four subband samples, which the next frame's HFLAG resets or the first
  lead frame supplies; it only matters once the tables exist.
- **Silence is counted, by cause.** A frame that cannot be decoded plays as silence of its length, as for
  AC-3. `audioconv::Stats` counts, per `Stream`, frames with sound, frames silent because the decoder lacks
  ADPCM or VQ tables (`DtsError::NeedsTable`), and frames silent for any other reason (damage, another
  length or rate than the track's). The first missing-table frame of a stream logs one line at info
  level, without a name ("DTS sound uses a code book this decoder lacks ... play as silence"); `Stream::conversion_stats()`
  returns the three numbers for tests and for a later diagnostics endpoint. Not added to the HTTP API.

As built: `src/remux/codec.rs` (`ddts`, `A_DTS` entries, `frame_samples`), `mp4.rs`/`mp4stream.rs`,
`ts.rs`/`tscodec.rs` (`dts_units`)/`tsstream.rs`, `avistream.rs`, `audioconv.rs` (`Source::Dts`,
`Stats`, `dts_span`, `dts_lead`, a `Layout` that now carries planes by role for every codec),
`segmenter.rs`, `web/src/pages/watch/codec.ts`.

Verification:

- The player page says when converted sound came out silent for lack of a decoder table: `StreamReady.silent_audio_frames`
  (frames so far, from `Stream::conversion_stats()`; damage is not in it) turns on a banner under the player, and it
  grows as segments are converted. `tests/fixtures/mkv/av1_dts_adpcm.mkv` (ffmpeg `-dca_adpcm 1`) proves it end to end.
- `tests/fixtures/{mkv/av1_dts.mkv, mp4/h264_dts.mp4, ts/h264_dts.ts, avi/h264_dts.avi}` (ffmpeg's `dca`
  encoder, 5.1 at 768 kbit/s, a 440 Hz tone in all channels, recipe `tests/fixtures/dts/gen_containers.sh`):
  `dts_tracks_get_a_converted_copy_in_every_container` opens each, checks the original is listed as `dts*` and
  the copy as `flac` with 6 channels at 48 kHz, that every segment is the same bytes forward and when seeking
  backwards, that there are FLAC frames, no frame silent for a missing table and at most 2 for any other
  reason (a frame cut by a segment's end in AVI or TS).
- audioconv unit tests: the overlap above; missing-table frames (ADPCM and VQ) and a damaged one become
  silence of the right length and are counted apart; extension substreams and chunks cut anywhere are
  re-framed; the `ddts` read-back.
- `codec.rs`, `mp4.rs`, `ts.rs` tests: the `ddts` box field by field, MP4 in both forms, TS access units
  with an extension substream behind the core.
- Web: `checkPlayability` picks the FLAC copy for `dtsc`, `dtsh` and `dtsl` and still names the missing
  codec when FLAC fails too.
- A real Chromium plays the DTS film (`docs/specs/streaming-probe/ac3.cjs`, `FILM=DTS`, 2026-11-04): the
  440 Hz tone comes out of the decoder at 441 Hz (-41 dB), and again after a seek into the next segment
  (441 Hz, -36 dB); one entry in the audio menu, no CSP violation, no console error.

What stays silent and what is unverified, after phase 2:

- Frames that need ADPCM or high frequency VQ (§26.5). The film plays with holes: a stream that uses
  prediction in many subbands is mostly silent. The count is in `Stream::conversion_stats()` and the info
  log line; the page does not say so yet.
- A real DVD or Blu-ray DTS stream (none was available), DTS-HD MA/HRA streams (only the core path is
  exercised, by hand-built access units), the little-endian and 14-bit sync forms in containers, an MP4
  with `dtsc`/`ddts` made by another muxer than this crate's own writer, DTS in FLV (not possible), Firefox
  and Safari playing the copy through a real sound device.
- Speed of a long run: 5.1 at 48 kHz decodes about 7 times faster than real time on one core in a debug
  build (§26.5); a segment of ten seconds costs the decoder under 1.5 s in debug, far less in release.

## 27. Another screen: cast, AirPlay, player apps

The player's own element plays from a MediaSource (hls.js), which has no URL a TV could fetch, and a
TV has no session cookie. So the page asks for a link that carries its own credential, and hands it
on.

- **Link:** `POST /api/v1/stream/{id}/cast` (`{audio}`) answers `url` (https, on the address the
  page was opened at or `PREDATARR_PUBLIC_ORIGIN`), `http_url` (only when Settings allow casting over
  http) and `expires_at`. The path is `/cast/<stream>/<expiry>/<tag>/master.m3u8`, the tag a keyed
  digest of stream, owner and expiry: twelve hours at most, dead as soon as the stream ends, checked in
  constant time, failures throttled per address. A stream ends when its owner's API key is revoked, or
  the user is deleted, renamed, given another role or a new password, turns two-factor on or has a session revoked
  (signing out ends nothing); and a link whose maker no longer
  exists (`predatarr user delete` beside the running server) or whose key has expired opens nothing. It serves the stream's playlists, init and media
  segments and subtitles, read-only, with `Access-Control-Allow-Origin: *` (no cookie is ever sent),
  and its requests keep the stream alive like the page's. The access log keeps only `/cast/…`, and
  the link names no release. It opens the media routes (playlists, init, segments, subtitles) and
  nothing else: not the download, not the pictures (§25), not the stream's state. Five wrong links
  from one address lock it out for 15 minutes (the same throttle as a wrong download token).
- **Plain http:** a Chromecast or Apple TV cannot be taught predatarr's own CA, so with its own
  certificate a TV refuses the https link. *Allow casting over http* (Settings, off by default) lets
  the `/cast` paths, and nothing else, answer on the shared port's plain http. The film then crosses
  the local network unencrypted, which is the trade the switch names; behind a reverse proxy with a
  public certificate, leave it off.
- **Page:** a "Play on another screen" button in the skin's control bar (a screen with waves, its
  screen filled while the film is on a TV; see §41.2 for how bar buttons are placed) opens the menu.
  *Send to a TV* gives the link to a second, hidden video element and opens
  the browser's picker: the Remote Playback API (Chrome on Android and desktop: Chromecast, Android
  TV) or Safari's AirPlay picker. The TV starts at the page's time and the page pauses. *Open in a
  player app* (Android) is an intent link: VLC and others play it, and can cast it themselves. *Copy
  link* works for any player.
- **Proof:** `tests/stream_api.rs` plays a stream through its link with no cookie (playlists stay
  under the link, a range request, subtitles, CORS and the preflight), rejects a tampered expiry or
  tag, another stream's name and an expired link, locks out a guessing address, ends the link with the
  stream, and keeps plain http shut until Settings allow it and then opens only the link.
- **Unverified:** every real device (no Chromecast, Android TV, Apple TV, Android phone or iPhone
  was at hand); whether a given TV takes FLAC from §21 or HEVC; AirPlay of a link (rather than
  mirroring) from Safari.

## 28. Playing your own NZB (written before the code)

An NZB that did not come from a search plays like one that did: a file the person has, text they
pasted, or an address that serves one.

- **Start:** `POST /api/v1/stream/nzb` takes `{text}` or `{url, proxy?}` (exactly one) and an
  optional `name`. It starts the same session (`begin`), answers the same `StreamInfo`, and every
  later route (state, media, save, files, download) is the one a search stream uses. The stream's
  key is `own:` plus the digest of the text, or `url:` plus the digest of the address, so the same
  file again joins the running stream. The per-user and total limits apply (§9.2): a second start
  while one runs answers 429 `stream_limit`, and the page says so.
- **Text:** up to 16 MiB (`OWN_NZB_BYTES`; the request body, which carries it as JSON with the quotes
  escaped, may be 24 MiB; larger is 413 before it is read). The GUI reads an uploaded `.nzb` as text
  in the browser. `nzb::parse` checks it inside the session, off the async threads: a file that is
  no NZB fails the stream with `bad_nzb` and a fixed text, so the page shows it like any failure.
- **Address:** https only, no credentials, no whitespace, at most 2048 characters. An address that is
  a local or link-local literal is refused with 400 before anything is fetched. The fetch is
  `upstream::download` with the rules of an indexer's release link (`OWN_NZB_RULES`: a body that
  looks like an NZB, an HTML or JSON answer refused, three redirects at most and only to the same
  host, each hop re-checked) and **public addresses only**, as for a link from a public indexer: the
  client's resolver drops local answers, and names that can only be local (`.lan`, `.local`, no dot)
  are refused. `proxy` names a saved proxy (Settings, Proxies) to fetch through; the proxy then
  resolves the name. The fetch runs inside the session, so a refusal or a dead address fails the
  stream with `nzb_unreachable` and a fixed text; the address and the file never reach a log.
- **Name:** `name` if given, else the first file's name in the NZB, else "Unnamed release". It is the
  title of the stream and of a library entry.
- **Save:** the same `POST /stream/{id}/save` (the NZB is sealed in the library as for any stream).
- **Auth:** the same as the other stream routes (a login or API key; every principal is an admin).
- **Names:** like a manual search, the text, the address and the names inside never reach a log, the
  request log or the AI API.
- **Page:** an "Open an NZB" card on the NZB library page (button, drop target, paste, address) and
  a drop target on the search page. Dropping on a page that is not one of these does nothing.
- **Proof:** `tests/stream_api.rs` (`an_nzb_given_as_text_plays_joins_itself_and_can_be_saved`,
  `an_nzb_start_is_checked_before_anything_is_fetched_or_played`), unit tests in
  `src/http/routes/stream_own.rs`. Unverified: a fetch from a real host (the existing download tests
  cover `upstream::download` itself).

## 29. Surviving a reload

The page used to stop its stream the moment it unloaded, so F5 killed a film that was nearly ready.

- **Detach:** `POST /api/v1/stream/{id}/detach` (204; 404 for another user's stream). The page sends it
  on `pagehide` (a `keepalive` fetch), where it used to send `DELETE`. The stream then lives for
  `detach_grace` (30 s, `Limits`) and ends with the reason `left` in the history. Anything the owner
  asks of it in that time takes the detach back (`Session::resume`, which `Sessions::get` calls), so a
  reloaded page that polls `GET /stream/{id}` keeps it. Requests that keep a stream alive without a
  user (a cast link) also keep it, since the grace counts from the later of the detach and the last
  access. A second detach does not push the end out.
- **Navigation still frees at once:** leaving the page by a route change keeps its `DELETE` after one
  second (§12.5). Starting another stream frees the user's detached ones immediately, so they do not
  wait out the grace for their per-user slot.
- **Restartable addresses:** `/watch/library/:entry` starts (or joins, since the stream's key is the
  entry's digest) the stream of a library entry and then shows it. A bookmark, F5 or an installed
  app's shortcut works; the resume question (§12.5, §24) picks the place up. The library's Watch
  button is a link to it. A stream from a search has no such address (its link expires), so a reload
  of `/watch/<id>` within the grace re-attaches, and after it says the stream has ended.
- **Proof:** session unit tests (`a_page_that_is_gone_…`, `a_stream_kept_for_a_return_…`), the route
  test in `tests/stream_api.rs`, `web/src/pages/watch/WatchPage.test.tsx`.

## 30. Moving through a season pack

- **Order:** a release's videos are ordered by season and episode (`S01E02`, `1x02`, `E02`,
  `Episode 2`), then by natural name order (`E2` before `E10`); samples are left out when other
  videos exist (`web/src/pages/watch/playlist.ts`). No server change: the order is made from
  `GET /stream/{id}/files`.
- **Page:** with two or more videos, a bar under the player shows Previous, "S01E03 · 3 of 10" and
  Next. A switch is the file browser's own pair of routes, `POST /browse` then `POST /files/{n}/play`.
  When a video ends and *Play the next one automatically* is on (a local setting, on by default), a
  five-second countdown with *Play now* and *Cancel* starts the next one.
- **Library folders:** a library entry also offers *Next in the folder* (the folder's entries in the
  same order). Taking it stops the stream and opens `/watch/library/<next>`, because the per-user
  limit is one.
- **Position:** each file has its own resume key (§24), so the resume question appears for a file
  that was started before.

## 31. Language wishes

Kept in the browser (`localStorage`, language codes only, nothing about a release).

- **What hls.js and the skin do with the flags (read in hls.js 1.6 and Video.js 10.2):** hls.js
  selects the rendition marked `DEFAULT=YES` on its own and shows it. `FORCED` is parsed but only
  used as a match key for `subtitlePreference`; nothing acts on it by itself. The skin's captions
  menu knows neither flag and does not draw cues (the browser does). So `FORCED` was emitted and
  never acted on.
- **Wishes:** a sound language, and a subtitle choice (the file's own, off, or a language), set in
  the "Language and subtitles" panel under the player. The last subtitle choice made in the player
  is remembered for the sound language that was playing, and wins over the general one.
- **At the start:** the first sound track in the wished language that this browser can decode (else
  the file's default, as before). Then, once, the subtitle track: the remembered choice for this sound
  language, else the general one (a full track before a forced one), else, when the sound is not in the
  wished language, a forced track (that language first). Nothing wished and the sound in the wished
  language: hls.js's own default stands.
- **Proof:** `langPrefs.test.ts`. Unverified in a real browser: that the Video.js store's
  `selectSubtitlesTrack` after hls.js's own pick leaves no flash of the default track.

## 32. Subtitle timing and looks

- **Delay:** a plus or minus offset in tenths of a second (at most 60 s), kept per release under its
  `resume_key`. The cues the browser holds are moved on the client (their original times are kept, so
  moving twice does not add up), once a second while anything is moved, since cues arrive with each
  segment. The server is not involved and does not know.
- **Looks:** size (75 to 200 %), colour (four), background (dark, none, solid) and position (lifted by
  0 to 6 lines), as the viewer's own setting. They reach `video::cue` as custom properties set on the
  video element. Colours and sizes come from fixed lists, never from the file: ASS styling stays
  dropped (§10), so a file cannot restyle anything.
- **Proof:** `subtitleTuning.test.ts`. Unverified: `::cue` honouring custom properties on every
  browser (not run in a real browser yet).

## 33. Opening the stream in a desktop player

The cast link of §27 is a plain https (or, if allowed, http) URL that carries its own credential, so
VLC, mpv and Kodi can play it. The Cast menu (off Android, which has its intent link) adds: a
downloaded `predatarr.m3u8` playlist with that one URL, an *Open in VLC* link (`vlc://<url>`), and
*Copy the VLC command* / *Copy the mpv command*. There is no second token and no server change: the
link has the same twelve-hour life, the same scope (media routes of one stream only) and dies with the
stream. Only links made of characters that need no quoting go into a file or a command
(`players.ts`); anything else is not offered. With predatarr's own certificate a player may refuse
the https link (mpv: `--tls-verify=no`), as a TV does: *Allow casting over http* in Settings applies.
Unverified: opening the playlist in a real VLC, mpv or Kodi.

## 34. Converting E-AC-3 sound for the browser

Dolby Digital Plus (E-AC-3) is the sound of nearly every streaming-service release (WEB-DL), and
Chrome and Firefox cannot decode it: those films played without sound ("No sound: this browser
cannot decode Dolby Digital Plus (E-AC-3)"). The server now decodes such a track and hands the
browser FLAC, the way §21 does for AC-3. Edge and Safari keep the real thing.

### 34.1 Decisions

- **The §21 mechanism, unchanged.** An `ec-3` track gets one extra FLAC track after the backend's,
  `converted_from` naming it; the page asks the browser about both forms (§12.2) and plays the one it
  can. Playlists, init segments, `?audio=N`, the segment cache and the player learn nothing new;
  `codec.test.ts` pins that the page picks the copy for `ec-3`.
- **One syncframe becomes one FLAC frame of the same length**: 256, 512, 768 or 1536 samples (1, 2,
  3 or 6 blocks). The length comes from the container's frame duration when it states one, else six
  blocks; a frame of another length or rate than the track's, or one that cannot be decoded, is
  silence of the track's length. `flac.rs` learns the three short lengths.
- **Substream 0, and for 7.1 its dependent substreams.** Annex E §3.8.2: a decoder that plays 5.1 or less
  decodes only independent substream 0, which carries the 5.1 downmix of a bigger program; one that plays more
  also decodes the dependent substreams (`strmtyp` 1) behind it, whose channels replace or add to the
  independent ones. An access unit is therefore substream 0 and the dependent frames right behind it, and
  that is the unit the converter keeps (a container sample, or cut at the sync words when a container splits
  them). **A track is eight channels** when a dependent substream of its first access unit puts channels on
  the back pair (Lrs/Rrs, table E2.5; the container's own count of 8 counts too) and **otherwise six or
  fewer**; a 5.1 track never decodes dependent frames. The eight channels are FLAC's order for 7.1: L R C LFE
  Lrs Rrs Ls Rs (back pair before the sides). Where each coded channel of a dependent frame goes is its
  `chanmap` (table E2.5, most significant bit first, a pair taking two adjacent coded channels): L, C, R, Ls,
  Rs, Lrs/Rrs and LFE have slots, and each replaces what substream 0 had there; Lc/Rc, Cs, Ts, Lsd/Rsd,
  Lw/Rw, Vhl/Vhr, Vhc, Lts/Rts and LFE2 have none and are left out. Without a `chanmap` (`chanmape` 0) the
  channels are those of `acmod` and `lfeon`. A map whose locations do not add up to the coded channels is
  refused. Each dependent substream id keeps its own overlap. A missing, damaged (CRC), foreign or
  differently timed dependent frame leaves the 5.1 of substream 0 for that unit (the back pair silent, the
  sides those of substream 0), and the next unit is decoded as normal. Further independent substreams (other
  programs) are cut out.
- **AC-3 frames in an E-AC-3 track** (`bsid` 0 to 8, which Annex E §2.3.1.6 requires a decoder to
  play) go to the §21 decoder and share its overlap.
- **Rates**: 32, 44.1 and 48 kHz, and the half rates of `fscod2` (24, 22.05 and 16 kHz, always six blocks),
  which FLAC has codes for. The `dec3` box has two bits for the rate and no name for a half rate, so the box
  written for such a track holds the reserved code 3 and the sample entry's own rate field carries the rate;
  the channel count and the rate of a track are read from its first syncframe, not from the container (a
  container may state the wrong one or none), as for DTS (§26). The converted copy has the half rate in its
  FLAC header (`flac::supports_rate`) and its frames are 1536 samples long.
- **`dynrng` is applied, `dialnorm` is not**, as for AC-3 (§21.1). Mixing metadata, `pgmscl`,
  `extpgmscl`, panning and the converter fields are read past and not used. In 7.1 each substream's own
  `dynrng` scales its own channels; §3.8.5 asks for the last dependent substream's `dynrng` and `compr` to
  apply to the whole program, which is not done (ffmpeg does not either, and the 15 streams above, which
  carry `dynrng` words, agree with it).
- **No setting**: a segment costs milliseconds of one core (28.5).

### 34.2 Decoder

`src/codec/eac3`, written from ATSC A/52:2012 Annex E, with the AC-3 parts shared with `src/codec/ac3`
(bit reader, exponents, parametric bit allocation, grouped mantissas, coupling, rematrixing, dynamic
range, transforms and window), not copied. Tables are generated from the standard's text by
`docs/specs/streaming-probe/eac3-tables.mjs`, each citing its table.

Decoded: `strmtyp` 0 and 2, substream 0, and `strmtyp` 1 dependent substreams (`decode_dependent`, `units.rs`); 1, 2, 3 and 6 blocks; frame-based exponent strategies
(table E2.10) besides per-block ones; the default bit allocation, fast gain and banding structures;
block switching, dither, coupling with phase flags, rematrixing (the band counts of E3.3.2); the
Adaptive Hybrid Transform (the high efficiency bit allocation of table E3.1, vector quantization of
tables E4.1 to E4.7, gain adaptive quantization in all four modes with its tags and the remapping of
table E3.6, the inverse DCT of E3.4.5); spectral extension (translation with wrapping, noise
blending, the attenuation notch of table E3.14); skip fields, block start information and the
converter fields read past. Frames are checked by their one CRC (§3.2) before any block is read.

Two places where the text extracted from the PDF is wrong and the code follows ffmpeg's output:
the radicals are lost in the inverse DCT of §3.4.5 (it is `sqrt(2) * R_j * cos(...)` with
`R_0 = 1/sqrt(2)`, not `2 * R_j`), and a fast gain code absent from a later block is reused, not
reset to the default (§2.3.3.28).

Refused, as an error for that frame (silence of its length, never noise):

- **Enhanced coupling** (`ecplinu`). No encoder in use for films writes it as far as could be found
  (ffmpeg's encoder cannot, and ffmpeg's decoder, which VLC, mpv and Kodi use, does not handle it
  either), and the tables E3.7 to E3.12 and the angle and chaos processing of E3.5 could not be tested.
  Not attempted: ffmpeg's decoder answers "Enhanced coupling" with an error, so a generated stream
  could not be compared with anything and the tables would stand on the extracted text alone.
- **SNR offset strategies 2 and 3** (`snroffststr` 1 and 2, offsets sent per block). ffmpeg and the
  text of Annex E place these fields differently (ffmpeg has one more bit in block 0 and none in the
  later blocks); nothing settles which real encoders follow, and Dolby's send the frame-based form.
  *Bisected against ffmpeg 8.1* (`write_snr_streams`: 8 generated streams, each once frame-based and once
  per strategy and placement rule with the same offsets in every block, so the sound must be equal): with the
  text's placement (no `snroffste` in block 0, one in each later block) ffmpeg reports errors and plays
  something else in all 12 decodable pairs; with one flag bit in block 0 and nothing at all in later blocks
  its output is identical to the frame-based stream in all 12 (both strategies). So ffmpeg reads the offsets
  of block 0 only, which cannot be reconciled with the text for a stream that sends offsets or flag bits in
  later blocks. No real encoder's output was available to decide, so the frames stay refused rather than
  guessing one of two incompatible readings.
- **Spectral extension or coupling switched on in a block after block 0.** The standard allows it;
  ffmpeg decodes it differently and no encoder is known to do it. Switching off, or changing the
  parameters of what is on, is decoded (and agrees with ffmpeg).
  *Tried* (`write_late_streams`, generator option `late`, the refusals lifted for the experiment): decoding
  the text's syntax, 41 of 51 streams with one late switch-on of coupling agree with ffmpeg within 2/32768
  and 10 do not; in those ffmpeg itself reports "exponent out-of-range" or an impossible spectral
  extension range, i.e. it loses the bit position, while this decoder reads the frame to its end. Neither
  the channel mode, the block, the band structure, the channel flags nor the phase flags changed the ratio,
  and the cause in ffmpeg was not found. Spectral extension switched on late was not separated from it.
  The text reading may well be right, but that cannot be shown without an oracle, so they stay refused.
- A frame that fails its CRC, breaks the syntax (exponents out of range, reused before they were
  sent, a reserved value), or says `bsid` 9, 10 or above 16 (§2.3.1.6: mute).

**Transient pre-noise processing is not applied.** Its data is read and checked. §3.7 describes it
as something "the reference decoder shall implement", but leaves the output undefined: "nearly any
pair of constant amplitude cross-fade windows may be used", the pseudo code names an undefined `tc`,
indexes its fade-out windows past their length, and the start of the pre-noise (`aud_blk_samp_loc`)
is given only by a figure. It also reaches into neighbouring frames. What leaving it out costs is
the pre-echo of a transient that any AC-3 decoder plays, and ffmpeg's decoder leaves it out as well
(its output on streams that carry the data, generated with it, equals this decoder's), so the film
sounds as it does in VLC, mpv or Kodi.

Safety as in §21.2: no unsafe code, fixed arrays, every index from the stream validated where it is
read or masked by its width, no allocation per block beyond what AC-3 does, and
`random_frames_never_panic` drives it with damaged frames past the CRC check.

### 34.3 Overlap across segments

As §21.3: the last half block of the frame before overlaps into the first block, so a converted
segment first decodes the last main syncframe of the segment before (from the kept tail, or read once
after a seek). A fragment converts to the same bytes however it was reached. Dither noise starts
afresh in each fragment, so the bytes are not those of converting the whole file in one go, and
differ from it only by that noise (below one step in 32768 for most films).

### 34.4 Verification

- **ffmpeg 8.1's decoder** (throwaway container, never in the product):
  - Nine streams from ffmpeg's own encoder (`tests/fixtures/eac3`, `gen.sh`: stereo, mono and 5.1
    at 32, 44.1 and 48 kHz and 64 to 640 kbit/s). The encoder leaves dither on, which is random in both
    decoders, so these agree to an rms of 0.3 to 2.2 steps of 32768 (worst 22) rather than 2.
  - 240 generated streams (`testgen.rs`, as for AC-3): random valid frames with 1, 2, 3 and 6 blocks,
    every channel mode, LFE, coupling and phase flags, rematrixing, spectral extension with
    attenuation and wrapping, AHT (VQ and GAQ, every mode), frame exponent strategies, block switching,
    delta allocation, skip fields, block start information, mixing and informational metadata,
    transient data, and AC-3 converted streams (`strmtyp` 2), dither off. Of the 218 that ffmpeg
    decodes (it cannot decode the 22 half-rate ones), **all 218 agree within 2/32768 without AHT; with
    AHT, 186 of 218 agree within 2/32768 and the other 32 within 259, most within 10** (see below). Eleven of them are committed with ffmpeg's output
    (`generated_streams_sound_like_ffmpeg`, within 2/32768).
  - The AHT streams were made with the AHT channels narrow and well supplied with bits: ffmpeg
    dithers the empty bins of an AHT channel whatever `dithflag` says and its noise is random, so
    channels with empty bins differ from this decoder (which dithers as the flag says).
- **Half rates** are read like the full rates they halve (24 from 48, 22.05 from 44.1, 16 from 32
  kHz, for the hearing threshold table) and a test checks that a half-rate stream decodes to the same
  samples as its bits read at the full rate. **What this proves and what it does not**: ffmpeg's parser and
  decoder refuse the half rates ("Reduced sampling rate is not implemented"), so no independent decoder
  has ever played one and no encoder in reach writes one. What is checked is that the half-rate path is the
  full-rate path with another rate code: `half_rate_frames_convert_to_the_samples_of_the_rate_they_halve`
  rewrites ffmpeg-encoder streams (48, 44.1 and 32 kHz, 5.1) into 24, 22.05 and 16 kHz frames with the same
  bits and checks that the converter's samples equal those of the full-rate frames, that the FLAC frames
  carry the half rate, and that a frame of another rate is silence; `a_half_rate_eac3_track_gets_a_converted_copy_at_the_half_rate`
  runs a Matroska file (the AV1 fixture, its audio frames rewritten to 24 kHz, the container still saying 48)
  through `Stream`: the copy is listed with six channels at 24 kHz, its FLAC header says so, every segment
  converts, no frame is silent. Whether a real Dolby tool writes the half rates the way the standard's text
  says (bit allocation from the full rate halved, the hearing threshold column of the full rate) is not
  known.
- **7.1 (dependent substreams)**: ffmpeg 8.1 decodes them (`ffprobe` says 8 channels, 7.1, for a stream of
  access units) and its eight channels are FLAC's native order, so they are an oracle for the shape real
  encoders write. `testgen::access_units` makes an independent 5.1 substream with random tools plus a
  dependent substream (acmod 2/2, `chanmap` Ls Rs Lrs Rrs); of 15 such streams (8 frames each, different
  tool sets: coupling, SPX, block switching, delta allocation, skip fields, mixing metadata, dynrng) **all 15
  agree on all eight channels within 2/32768** (worst 2, rms 0.02 to 0.14); two (3 frames) are committed
  with ffmpeg's output (`p71_a`, `p71_b`, `a_71_program_sounds_like_ffmpeg`). With a dependent substream
  of one centre channel and no `chanmap` (it only replaces the centre) ffmpeg plays 5.1 and ignores it, as
  a 5.1 track does here: 15 of 15 equal (`p51_dep`). **With a dependent substream that carries only the back
  pair (`chanmap` Lrs/Rrs) ffmpeg's eight channels contradict themselves** (its centre differs from its own
  decode of substream 0 alone, in 6 of 15 streams by up to 34684, its side left channel is silent and its
  side right a copy of the back left); ours agree with ffmpeg on L, R, LFE and the back pair (worst 1) and
  take centre and sides from substream 0 as the standard says; the test (`p71_back`) compares only those
  channels with ffmpeg. The standard's rule for the sides (a channel a dependent substream does not carry
  stays) is followed there without an oracle.
- **The whole path**: `eac3_tracks_get_a_converted_copy_in_every_container` (MKV, MP4, MPEG-TS: the
  copy is listed, converts the same way forward and seeking), the audioconv tests (FLAC frames of 256
  to 1536 samples, 7.1 samples cut to their main frames, a primed fragment).
- `random_frames_never_panic`: damaged frames past the CRC check.

### 34.5 Speed

Decoding 5.1 at 48 kHz (32 ms of sound per frame), one core, from `decode_speed`:

| Stream | Release build | Debug build |
|---|---|---|
| 5.1, 48 kHz, 640 kbit/s (ffmpeg's encoder) | 0.29 ms per frame (1 % of real time) | 2.7 ms |
| 5.1, 48 kHz, 192 kbit/s | 0.13 ms | 1.8 ms |
| generated, AHT and SPX | 0.13 ms | 1.6 ms |

Decoding alone; the remix and the FLAC encoder add the cost §21 measured. A six-second segment is
about 190 frames, so decoding it costs 25 to 55 ms in a release build.

### 34.6 In a browser

`docs/specs/streaming-probe/ac3.cjs` with `FILM=EAC3`: a real Chromium (Playwright 1.64 image, no
E-AC-3 decoder: `isTypeSupported('audio/mp4; codecs="ec-3"')` is false) plays the AV1 + 5.1 E-AC-3 film
(`av1_eac3.mkv`, ffmpeg's encoder at 448 kbit/s) from the search page. The player asks for the
converted track (`master.m3u8?audio=1`), the page says nothing about missing sound, the 440 Hz tone
measured after the browser's decoder is at 441 Hz and -41 dB, and after a seek into the next segment
it is there again (441 Hz, -36 dB); no Content Security Policy violation, no console error.

### 34.7 Not verified

Real films from Dolby encoders (the streams compared come from ffmpeg's encoder and from the
generator), dependent substreams of a real 7.1 film (the access units were generated and
muxed into Matroska by ffmpeg; no real 7.1 file, no MP4 or MPEG-TS holding one, no film whose first access
unit lacks the dependent frame while later ones have it, which would be converted as 5.1), the real
channel placement of Lsd/Rsd, Lc/Rc and the other locations left out, E-AC-3 at fewer than six blocks in a real container, the frames refused above, any
file that sets `snroffststr` 1 or 2 or switches SPX or coupling on after block 0 (silence in this
decoder), Firefox playing the converted track through a real sound device, Edge and Safari choosing
the real track.

## 35. Watched marks

Built on the server's positions (§24); the table `stream_position` gains `duration`, `watched` and
`library_id` (migration 0094). Still no name anywhere: the key is the keyed digest of the file's name.

- **Mark:** `PUT /positions/{key}` takes `duration`, `watched` and `library` besides `seconds`.
  Past nine tenths of a known `duration` the release counts as watched on its own (the player also
  sends `watched: true` once it is there, since a position near the end is stored as 0). `watched:
  false` by hand clears it; a save that says nothing leaves the mark as it is, so watching the
  first minute again does not unmark a film. `GET` answers both.
- **Library link:** `library` ties a position to a saved NZB (ignored when no such entry exists; the
  row goes with the entry). `GET /api/v1/watch/progress` answers, per entry the principal has
  watched, the latest position (`seconds`, `duration`, `watched`, `updated_at`), newest first. For an
  entry holding several films (a season pack), the entry shows its latest file's state.
  `PUT /nzb-library/{id}/watched` marks a whole entry by hand (every position of it, or a row of its
  own for an entry nobody played).
- **Files:** `GET /stream/{id}/files` gives each video its `resume_key`, `watched` and
  `resume_seconds`, from one query; the list shows a *Watched* chip and a toggle.
- **Library page:** a *Watched* chip or "41:12 of 2:01:30" on each row and a toggle. No Continue
  watching row: the list itself shows what was started.
- **Dashboard:** no row either. `GET /api/v1/watch/continue` answers up to eight unfinished entries of the
  principal with their name, position, length and poster version (eight lookups by primary key at
  most). The names stay out of the AI API, as above.
- **AI API:** `/ai/nzb-library` gains `positions` with three counts (rows, watched, tied to an
  entry); keys and names stay out.
- **Proof:** `db::positions` tests, `tests/positions_api.rs`, `Files.test.tsx`, `NzbLibrary.test.tsx`.

## 36. Stream limits and bandwidth caps as settings

The limits compiled into `Limits::default()` (one stream per user, three in all, two minutes idle) and
the new reload grace (§29) are settings in Settings, Usenet, `PATCH /api/v1/usenet/settings`; the
defaults are what ran before (1, 3, 120 s, 30 s), so nothing changes on an install until someone
does. Ranges, checked on the server and the page: streams per user 1 to 10, in all 1 to 32 (a user
may not have more than the total), idle 30 to 3600 s, grace 5 to 300 s, caps 0 to 100 000 Mbit/s
(0 = off). They apply to the running registry at once (`Sessions::set_limits`); a running stream is
never cut by a lower limit, only a new start is refused. Each change is audited. The refusal text no
longer says "as it is set to": it names Settings, Usenet. `/ai/streams` shows the limits in force,
caps in bytes per second.

- **Download cap:** a token bucket (`usenet::throttle`, the generic cell rate form, one second of
  burst) in the fetch path: after an article came down and its connection went back to the pool, the
  fetcher waits for its encoded bytes before decoding. It covers everything that goes through the
  fetcher (streams, library checks, the grab check). Off, it costs one atomic load per article. A
  caller over the cap sleeps; no thread blocks, and no connection is held while it does.
- **Sending cap:** the same bucket in front of what is sent to players: a segment waits until the cap
  allows its bytes before the response starts (so the average holds, not each packet), and a
  download takes its chunks through it. Playlists, subtitles and init segments are small and pass.
  Over a cast link it applies too.
- **Proof:** `usenet::throttle` tests (paused time), `usenet::fetch` cap test, `tests/stream_api.rs`
  (`stream_limits_and_caps_are_settings…`), `UsenetCard.test.tsx`. Unverified: a real provider
  under a cap, whether a low sending cap makes hls.js stall (the page then shows "Waiting for
  Usenet…" for what is the cap).

## 37. Two primary providers at once, and a data quota

- **Spreading:** providers were asked strictly in order, so a second primary only served after a miss
  or an outage. `Fetcher::plan` now orders each article's providers: primaries with room first, the
  less busy first (in thousandths of their connections; equal ones take turns), then the backups,
  then a primary near its quota. Misses and outages still fall through the whole list, so the
  article is found wherever it is. Health checks (`stat`) use the same order. Without a policy (the
  fetcher built by a test or by nothing that sets one) the order given is kept, as before. The
  guide's sum over all primaries' connections is now true.
- **Quota:** `PUT /api/v1/usenet/providers/{id}/quota {gb, days}` (0 to 1 000 000 GB, 1 to 366 days;
  0 GB = none; audited). The fetcher counts the encoded bytes that came from the provider; at 90 %
  of the quota the provider goes to the end of the list ("last resort"), at 100 % it is not asked
  until the period ends, and when every provider is spent a read says "unavailable", not "missing".
  A period starts at the first article after the quota is set and lasts `days`. The count survives
  a restart: the hub writes it to `usenet_provider.quota_used_bytes` every minute and when the
  registry is replaced (a rebuild carries it over in memory), and a changed limit is taken live
  (turning a quota on or off rebuilds the registry, as any provider change does).
- **Shown:** the Streams page's providers table has a "Data this period" column with the use and
  "Last resort" / "Used up"; `/usenet/status` and `/ai/usenet/runtime` carry `backup` and `quota` per
  provider; Settings, Usenet has a Quota button per provider.
- **Default:** no quota, and spreading only differs from before for an install with two primaries.
- **Proof:** `usenet::quota` and `usenet::fetch` tests, `tests/usenet_api.rs`, `UsenetCard.test.tsx`,
  `Streams.test.tsx`. Unverified: a real block account, and that the provider's own byte count
  matches the encoded bytes counted here (they should agree within headers).

## 38. Subtitle files: in the release, and from the viewer

Text tracks inside the video file are §10. Two more sources of subtitles are added, both plain text
files; both end as WebVTT with the same cleaning (§10: three tags survive, styling, positions and
drawings are dropped, `-->` is broken).

### 38.1 Files in the release (`stream::sidesubs`, `remux::subfile`)

When a video is opened, the release's file list (§22) is searched for `.srt`, `.vtt`, `.ass` and
`.ssa` files that belong to it, and each is offered as one more subtitle track after the video's own,
marked `external: true` in `StreamReady.subtitles`. The master playlist lists them like any other
text track (`subs/{k}.m3u8`, `subs/{k}-{n}.vtt`, `k` continuing after the embedded ones), so the
player needs nothing new. This also gives an MP4 release subtitles: MP4's own text tracks (`tx3g`,
`mov_text`) are not read.

| Topic | Decision |
|---|---|
| Which files | Next to the video (same folder, root included), or inside a folder called `Subs`, `Sub`, `Subtitles` or `Subtitle` that sits in the video's folder, at any depth below it (`Subs/Show.S01E01/2_English.srt`). With more than one video in the release (a season pack) the file's path must also contain the video's name. At most 16 files, each at most 2 MiB. |
| Not offered | `.sub` and `.idx` (VobSub pictures; the player's own VobSub path is §25 and works on the video's tracks), `.sup`, `.smi`, `.sbv`, anything that parses to no cue. No path of its own exists for those in a release, so none is invented. |
| Language | From the file name, with the table `lang.rs` already uses for Bazarr: `Movie.de.srt`, `Movie.German.forced.srt`, `2_English.srt`, `movie_fr.srt`. A word of four letters or more ("English") counts anywhere; a two or three letter code only as a segment of its own, so "It.Follows" is not Italian. `forced`, `foreign` set the forced flag, `sdh`, `cc`, `hoh` are labelled SDH. Unknown: `und`. |
| Menu text | The language's English name and where it came from: `German (forced) (file)`. The file name is never shown or sent: it names the release. |
| Reading | Each file is read once when the video opens, 6 s at most per file, in the order of the list; one that cannot be read is left out. It adds a few small reads to the opening and nothing to playback. |
| Characters | A byte order mark decides UTF-8 or UTF-16. Without one, valid UTF-8 is taken as it is and anything else is read as Windows-1252, which is what old SRT files are. |
| Formats | SRT and WebVTT: any block with a timing line (`-->`), cue settings after the end time ignored, `NOTE`/`STYLE`/`REGION` skipped. ASS/SSA: the `[Events]` `Format:` line says which fields are start, end and text; `Dialogue:` lines only; styles are never read. Up to 50 000 cues; cues with no text or no length are dropped. |
| Timing | A cue belongs to the segment its start falls in, like §10, and is moved by the video timeline's shift (`Stream::shift_ticks / 90` ms). Nothing is read for a segment: the cues are in memory. |
| Delay | The subtitle tuner (§32) moves them like any other track. |

### 38.2 Files from the viewer

On the player, "Add subtitles" (a captions box with a plus, in the skin's control bar beside its
captions button; §41.2) takes a file from the viewer's own disk. The browser sends it as hex in
JSON, as every upload does (the CSRF rule), `POST /api/v1/stream/{id}/subtitle-file`
`{ name, data, save }`. The server converts it (the same parser; the name picks the format, a name
without a known extension is looked at) and answers with the cues as JSON on the playlist's timeline,
which the page adds to the video as a text track (`video.addTextTrack`, `VTTCue`). 1 MiB at most
(2 MiB of hex), names up to 255 characters without control characters; 400 for a file that holds no
cue, 413 for too much, 409 `not_ready` before the stream is ready.

- **Session only** is the default: the server keeps nothing. The track is gone when the page is.
- **Keep with the library entry** (`save: true`, offered only for a stream whose NZB is in the
  library): the file is sealed (XChaCha20-Poly1305, AAD `nzb_subtitle:<entry id>`) into the table
  `nzb_subtitle` (migration 0101), without its name (it often names the film), with the guessed language
  and the forced flag. At most 8 per entry, they go with the entry. `GET /stream/{id}/saved-subtitles`
  returns them converted for any later start of that entry, which the page adds as tracks switched off;
  `DELETE /stream/{id}/saved-subtitles/{sid}` forgets one. 409 `not_saved` if the NZB is not in the
  library, 409 `subtitles_full` past 8. The AI API gets no new field: the files' text and names are not
  logged, and nothing about them is in the request log.
- Cues keep the cleaning of §10, so the page puts them into the video as `VTTCue.text` (which parses
  the three tags and entities) and never as HTML.

### 38.3 Online subtitle search is not built

Searching OpenSubtitles or similar from the player would send the release's name (or a file hash) to
a third-party service for every film watched. That breaks the rule that manual searches, grabs and
streams are never named outside predatarr (§13), and there is no way to
make the call without naming the film. The viewer can fetch a file in another tab and add it
with 38.2; there is no link to any such site in the player.

### 38.4 Tests

- `remux::subfile`: SRT with BOM and CRLF, sloppy times, tags and `{\an8}`; WebVTT with header, notes,
  styles, settings; ASS with comma text, overrides, drawings, comments, backwards times; UTF-16 and
  Windows-1252; every limit; a cue that tries to carry `-->` or tags; segment slicing and the shift;
  language guesses.
- `stream::sidesubs`, `stream::session`: path rules; a release with a loose `.srt` has the track in
  the master playlist, its playlist and its segments, and nothing is offered for `.sub`.
- `http`: the upload converts, refuses a file with no cues, a long name and too much, saves only for a
  saved NZB, caps at 8, lists and forgets, and is owner-only.
- Web: refusal rules, the track added with its cues, the others switched off, saved files kept off.
- Not run in a real browser: `addTextTrack` with cue markup in Chrome, Firefox and Safari.

## 39. Chapters

MKV and MP4 files can carry chapters. They are read when the file is opened and sent in
`StreamReady.chapters` as a list `{ start_ms, end_ms, title, skip }` (at most 500), on the playlist's
timeline (shifted like subtitles). Nothing is added to the playlists: a JSON list is enough for the
page, and a WebVTT chapters track would need a request per player. The page writes the list into a
text track of the player itself (39.2).

### 39.1 Sources

| Container | Where | Notes |
|---|---|---|
| Matroska | the `Chapters` element (before the first cluster, else through the SeekHead), the default edition (else the first not hidden); atoms may nest, parent first, to depth 4 | enabled and not hidden atoms only; the English or undetermined `ChapString`, else the first; times are nanoseconds. Ordered editions that point at other files are not followed. The element is read up to 2 MiB; damage ends the list, never the stream. |
| MP4 / MOV | the Nero `chpl` box in `moov/udta` (100 ns units); else the text track that a `tref/chap` reference names (each sample is one title, 16-bit length then text) | the first 500 samples, 4 KiB each |

Not read: the chapter segments of a `.xml` sidecar, DVD or Blu-ray chapter lists, MPEG-TS and AVI
(they carry none a browser would show).

### 39.2 What is shown

Chapters are part of the player's own controls, as on the large video sites (2026-11-13; before
that a strip of our own lay above the control bar and a "Chapters" button in the player's corner,
both beside the controls instead of in them).

- **The seek bar is cut at the chapter boundaries**, and pointing at it (or dragging) names the
  chapter there over the time, under the picture of §44. This is the Video.js skin's own chapter
  support: it reads the first text track of the kind `chapters`. The page adds that track to the
  video element (`addTextTrack`, mode `hidden`) with one cue per chapter, and says `change` on the
  track list, since cues alone raise no event. A film with fewer than two chapters gets no track,
  and its bar stays whole.
- **hls.js empties every text track of the element** each time it loads a playlist
  (`timeline-controller`, on `MANIFEST_LOADING`): on the first load, on a switch to another sound
  track, on a recovery. So the cues are written again when the element reports `loadstart`,
  `loadedmetadata` or `durationchange` and they are found gone (`tracks.ts`).
- **The chapter that plays is named in the control bar**, in a button after the seek bar drawn
  like the skin's buttons. A player narrower than 42rem (a phone) has no room for a name in its
  bar: there the button stands over the bar's start, and comes and goes with the bar.
- **That button opens the list**: every chapter with its start time, the one that plays ticked,
  focused and scrolled into the middle of a long list. Choosing one seeks to its start. The list is
  drawn like the other menus over the film (§12.3): above the button inside the player, or a sheet
  on a player too short for it.
- A **Skip intro**, **Skip recap** or **Skip credits** button while such a chapter plays. It seeks to the
  end of that chapter and hides in its last second. It is a fixed list of words matched whole against
  the lower-cased title: recap (`recap`, `previously`), intro (`intro`, `opening`, `op`, `op1`..`op99`),
  credits (`credits`, `ending`, `outro`, `ed`, `ed1`..`ed99`), in that order, so "Opening Credits"
  is an intro. An intro or recap longer than 5 minutes is a scene that happens to be called "Opening", so
  it gets no button; credits only after 60 % of the film. No audio or picture analysis: a file without
  named chapters has no button.
- Titles are untrusted text: control, zero-width and direction-changing characters are removed, white space
  is collapsed, they stop at 120 characters, an empty one becomes "Chapter N". The page shows them as
  text, never as markup. They are cleared in the diagnostics' copy of the stream (§13): the AI API
  has none.

### 39.3 Tests

`remux::chapters` (words, limits, ordering, the skip rules), `remux::mkv` (a fixture made with ffmpeg
and a hand-built EBML with nested, hidden, disabled atoms and two editions), `remux::mp4` (the same fixture as `chpl`
and as a chapter track, each alone), `stream::session` (chapters reach the ready info, none in the diagnostics), web (`chapters.test.ts`,
`Chapters.test.tsx`, `tracks.test.ts`).
Fixtures: `tests/fixtures/chapters/gen.sh`.

In Chromium, without a server (`web/e2e-mocked/chapters.audit.ts`, a wide player and a phone, under
the server's Content-Security-Policy, real playlists whose segments never answer): the parts of the
seek bar, the name over the pointer, where the button stands, the list and a seek from it, and the
chapters after hls.js emptied the track for another sound track's playlist. Not verified: a real
film from a real server, Firefox, Safari (which plays HLS without hls.js on an iPhone) and a real
phone's touch.

## 40. VP9, Vorbis, ZIP and disc images

- **VP9** plays from Matroska/WebM and MP4. It is copied, like AV1: the sample entry is `vp09` with a `vpcC`
  box. MP4 files carry their own `vpcC`; the codec string `vp09.PP.LL.DD` is read from it. Matroska keeps no
  configuration for VP9, so the box is built from what the track says: profile 0 and 8 bit, or profile 2 and
  10 bit when the file marks the video as HDR (PQ or HLG transfer); the level is the smallest that holds the
  picture size (`remux::codec::vp9_config`). This is a guess: the bitstream is not read, so a 10-bit film
  that does not say HDR, or a profile 1 (4:4:4) film, gets a wrong string. The player's codec check and
  hls.js use the string; the decoder uses the stream, so a wrong string at worst makes a browser refuse early.
  Fixtures: `tests/fixtures/vp9/gen.sh`.
- **Opus** was already passed through (Matroska `A_OPUS`, MP4 `Opus`).
- **Vorbis** is not offered: no browser plays Vorbis inside fragmented MP4 or TS, and converting it needs a
  Vorbis decoder (floor, residue and MDCT stages) that does not exist here. A film whose only sound is
  Vorbis plays without sound; the audio menu does not list it.
- **Video in a ZIP** release: built (2026-11-04), see §40.1.
- **Disc images** (ISO, BIN/CUE, VIDEO_TS, BDMV) are out of scope: they hold menus, several titles and
  protected or navigation-dependent streams that a segment copier cannot play.

### 40.1 Video in a ZIP release

A release can post its film inside one ZIP file (`film.zip`, usually with the files of the disc or the
scene's `.nfo`). `vfs::release` opens a posted file that sniffs as ZIP (`PK\x03\x04`) with the ZIP reader
(`vfs::zip`), lists its entries as the release's files, and plays the largest video among them like one
from a RAR or 7z archive (`Packing::Zip`, shown as `zip`). It is tried after RAR and 7z, so a release that
also holds those keeps its old behaviour.

What plays, honestly:

| In the ZIP | Plays | Why |
|---|---|---|
| A **stored** entry (method 0), the usual case: video does not compress | Yes, seeking as cheaply as in the posted file | The entry is a window on the posted file (`Extent`); a seek reads the articles it needs and no others |
| A **deflated** entry (method 8) | Yes, if the container can be read from the front: MP4 with the index first (`faststart`), MPEG-TS, AVI and FLV, and Matroska (the Cues are read from the end, which costs a decode of the whole entry once). A seek ahead decodes and discards; a seek behind the 8 MiB window decodes again from the start | `seqread` (`SeqFile`), the same machinery as a compressed RAR or 7z member. It is slow on a big film and the stream's progress says so (`compressed`) |
| **ZIP64** (a film past 4 GiB, or more than 65 535 entries) | Yes | Read from the ZIP64 end record and extra fields (this also lets the EPUB reader open them) |
| **Encrypted** (traditional or AES) | No: "an encrypted ZIP archive" | Decrypting needs a typed password and a second cipher; not built. ZIP's traditional encryption is also broken. Release the archive from the password at the source, or use RAR or 7z, which are supported with a key |
| Another compression method (bzip2, LZMA, zstd, deflate64) | No: "ZIP: a compression method" | Not built; a video rarely uses them |
| An archive in several parts (`.z01`, `.zip.001`) | No | Several-part ZIPs are refused by the reader; a plain split `.zip.001`… is joined as a file but not opened |
| A `.epub` | Not a film: left for the file browser | A book is a ZIP by name |
| Bytes that only look like a ZIP (`PK` and nothing after) | Stay a plain file; the release then says "the release is a zip archive" as before | |

Limits: at most 8 ZIP files of a release are opened and the 64 largest entries of each are looked into (one
read for the first kilobyte of each, to tell what it is); more is reported as `truncated`. The central
directory is read in one piece (4 MiB at most, 10 000 entries at most). Every size, count and offset is
checked against the file it came from, and a deflated entry is inflated only up to the size the directory
declares. The CRC-32 is checked when a whole entry is read (the EPUB path), not when a player reads part of
one: every posted article carries its own yEnc checksum already.

Tests: `vfs::zip` (stored window and seeks, deflate by decoding, ZIP64 end record and extra fields, refusals,
corruption sweep), `vfs::release` (stored film among other files, deflated film, ZIP64 film, encrypted
refusal, a ZIP of documents listed and an `.epub` left alone, junk that stays a plain file). Not verified: a
real 8 GB ZIP release on a real provider, and the player's behaviour on a deflated Matroska film (the unit
tests read bytes, no browser played one).

## 41. Picture shaders

The watch page can run a GPU shader over the picture: upscaling and line restoration for anime,
sharpening and upscaling for films and series, debanding for low-bitrate video. It runs **in the
viewer's browser only**: the server, the stream and every other device are untouched. It is **off by
default** and stays off until the viewer picks a shader with the player's **shader button** (two
stars, in the control bar just before the settings gear).

### 41.1 Presets

| Menu name | For | Files | Licence |
|---|---|---|---|
| Anime4K A | Anime from 1080p: blur, ringing and aliasing | Anime4K `Clamp_Highlights`, `Restore_CNN_M`, `Upscale_CNN_x2_M`, `AutoDownscalePre_x2`/`_x4`, `Upscale_CNN_x2_S` (Anime4K's "Mode A (Fast)") | MIT (Anime4K 4.0.1, bloc97; the AutoDownscale files are public domain) |
| Anime4K B | Anime from 720p or soft sources | as A with `Restore_CNN_Soft_M` ("Mode B (Fast)") | MIT |
| Anime4K C | Clean or grainy anime: upscale and denoise, no restore | `Clamp_Highlights`, `Upscale_Denoise_CNN_x2_M`, the downscalers, `Upscale_CNN_x2_S` ("Mode C (Fast)") | MIT |
| Anime4K A (light) | Mode A with the small networks, for phones and laptops | the `_S` restore and upscale | MIT |
| Anime4K lines | Darker, thinner line art (a style change) | `Darken_Fast`, `Thin_Fast` | MIT |
| FSR 1.0 | Films and series: upscaling 720p/1080p to a bigger screen | `fsr.glsl`: AMD FidelityFX Super Resolution 1.0, EASU then RCAS (sharpness 0.2 stops) | MIT (AMD), written for predatarr from the published algorithm |
| Sharpen / Sharpen (strong) | Films and series: detail softened by compression | `cas.glsl`: AMD FidelityFX CAS, sharpness 0.4 / 0.8 | MIT (AMD), written for predatarr |
| Deband | Any video: banding in skies and dark scenes | `deband.glsl`: four rounds of a random-circle average with a shrinking threshold, then light grain | predatarr's own |
| Deband + FSR 1.0 | Low-bitrate films on a bigger screen | `deband.glsl`, then `fsr.glsl` | as above |

The files are in `web/src/pages/watch/shaders/glsl/`, the Anime4K ones unchanged and with their
licence (`anime4k/LICENSE`); each file keeps its own notice, and they are served as they are.
Anime4K's larger networks (`L`, `VL`, `UL`) and its GAN variants were left out: they need a strong
desktop GPU and the GAN ones use compute shaders, which WebGL2 does not have.

### 41.2 How it runs (`web/src/pages/watch/shaders/`)

- **Control** (`ShaderMenu.tsx`). The button is put into the Video.js skin's control bar, before its
  settings button, and looks like the skin's own buttons (its size, round shape, accent on hover and
  while open, a tooltip "Picture shader: <name>"); its stars are filled while a shader runs. It shows
  and hides with the bar. The menu opens above the button, inside the player, drawn like the skin's
  menus but denser (lines of text over a moving film): "Off", then the presets in three sections,
  **Anime**, **Films and series** and **Any video**, each with its hint and a check on the one in
  use; arrows, Home and End move, Escape closes. With little room above the bar (a phone held
  upright) it opens as a sheet in the middle of the screen with the page dimmed, as the other menus
  over the film do there. A pick shows its name over the film for a moment. The skin has no public
  way to add a control, so the button relies on its settings button's class
  (`video-controls-settings-button`); should a skin release drop it, the button sits above the
  bar's right end instead, and the browser test below fails. "Add subtitles" (§38.2) and "Play on
  another screen" (§27) are bar buttons the same way (`BarControls.tsx`): one host before the
  settings button holds the three in a fixed order, adding subtitles, casting, the shader, and
  their menus share the placement, sheet, keys and look.
- **Format.** Every shader is an mpv user shader ("hook" file), the format Anime4K and most mpv
  shaders ship in. `hook.ts` reads `//!DESC`, `//!HOOK` (`MAIN` and `PREKERNEL` only), `//!BIND`,
  `//!SAVE`, `//!WIDTH`, `//!HEIGHT`, `//!WHEN` and `//!COMPONENTS`, and refuses anything else
  (`//!TEXTURE`, `//!COMPUTE`, other hook points) by name. Size and condition expressions are mpv's
  reverse Polish (`OUTPUT.w MAIN.w / 1.2 >`). A preset can set numeric `#define`s (CAS sharpness).
- **Plan** (`plan.ts`). For a film size and a picture size, the passes run in mpv's order (every
  `MAIN` pass, then every `PREKERNEL` one); a pass whose `//!WHEN` is false or that reads a texture
  nobody made is skipped, as in mpv. `OUTPUT` is the picture's box on the screen in device pixels,
  so Anime4K upscales only when the screen is at least 1.2 times the film, and FSR only when it is
  larger at all. Results share half-float textures as soon as nothing reads them (Anime4K A: 20
  passes in a handful of textures); a plan over 1 GiB of textures or with a side over 8192 is refused.
- **GPU** (`gl.ts`, `glsl.ts`). WebGL2 with `EXT_color_buffer_float` (or the half-float one): the
  video frame is uploaded with `texImage2D` each time the video presents one
  (`requestVideoFrameCallback`; `requestAnimationFrame` where that is missing), every pass draws into
  an RGBA16F texture with mpv's names (`NAME_tex`, `NAME_pos`, `NAME_size`, `NAME_pt`, `NAME_texOff`,
  `HOOKED_*`, `frame`, `random`, `input_size`, `target_size`), and the last one is drawn letterboxed
  onto a canvas over the video, with a four-tap filter when it is larger than its box. All programs
  compile before the first frame, so a shader that does not compile fails at once instead of
  stuttering the film. The canvas is at most 3840x2160 drawing pixels.
- **Loading.** The runner is its own chunk (`shaderEngine`, about 5 kB gzipped), never prefetched
  (`ON_DEMAND` in `web/scripts/prefetch-pages.ts`); the GLSL files are build assets (`?url&no-inline`,
  about 210 kB for all presets, 66 kB gzipped; `precompress.mjs` now writes `.br`/`.gz` copies of
  `.glsl` too), and a preset fetches only its own files once it is picked. Nothing needs a policy change: WebGL and `fetch` of the page's own assets are
  allowed by the CSP as it is, which the browser test serves.
- **Subtitles.** The canvas covers the video, and Video.js lifts the browser's own subtitles above
  everything in Chromium (`::-webkit-media-text-track-container`, z-index 20) while Firefox would
  draw them under the canvas. So while a shader runs the video carries `data-shaded`, the browser's
  subtitles are hidden, and `ShaderLayer` draws the showing track's active cues itself
  (`getCueAsHTML`, so WebVTT italics stay and no HTML is parsed), in the viewer's look (§32, read off
  the video's style), lifted by the subtitle tuner's line, and moving up with the control bar
  (`--media-caption-track-y`). Picture subtitles (§25) already sit in their own layer above.
- **The pick** is kept per release under its opaque resume key (`predatarr.watch.shader.v1`, the
  newest 200), like the subtitle delay: an anime episode keeps Anime4K, the next film starts off.
- **Failure.** No WebGL2, no half-float targets, a program that does not compile, a context loss or a
  file that does not load turns the shader off and shows "Shader off: <reason>" for ten seconds. The
  reason is one of the runner's own sentences; anything else (a browser error) reads "it could not
  start" and goes to the console. Each pick gets a new canvas, because the old one's context is
  released when it goes.

### 41.3 What it does not do

- It does nothing on a TV (cast, AirPlay), in picture in picture, in the video download, or for a
  poster taken from a frame: those use the video itself.
- iPhone Safari's own full screen shows the video element, not the page, so the shader is not seen
  there; the player's full screen (the page's) keeps it.
- HDR becomes SDR while a shader runs: the canvas is an 8-bit SDR surface.
- It costs GPU time. Anime4K A at 1080p to 4K is a mid-range desktop GPU's work; the light variant
  and FSR are meant for phones and laptops. There is no automatic "too slow" detection.

### 41.4 Tests

- `shaders/hook.test.ts` (directives, defines, every refusal, the RPN evaluator), `plan.test.ts`
  (stage order, `WHEN` and missing-texture skips, sizes, texture reuse, limits),
  `catalogue.test.ts` (off by default, per-release memory, every shipped file parses and plans at
  common sizes, Anime4K A's sizes at 4K, 1440p and 1080p, licences present), `Player.test.tsx` "the
  picture shader menu" (off by default, the list in its sections with its hints, the button in the
  bar before the settings button, the name on the button and over the film, keys, a pick mounts
  the canvas and is remembered, the failure reasons), `web/scripts/*.test.*` (`.glsl`
  precompressed, `shaderEngine` not prefetched).
- `web/e2e-mocked/shaders.audit.ts` in real Chromium (WebGL2 on SwiftShader), under the CSP read
  from `src/http/mod.rs`: every preset compiles and draws; against a line drawing at twice the film's
  size the upscalers beat the browser's smooth scaling (2026-11-05: Anime4K A 27.9 dB, B 28.4, C 33.3,
  light 28.9, FSR 31.2, browser 26.6); CAS and FSR raise fine detail and the strong CAS more; deband
  takes a band edge's step from 2.0 to 0.37 levels. On the watch page (desktop and a phone with every
  player menu): off by default, the button in the skin's bar before the settings button at its
  size, the open menu inside the player above the bar (a sheet on the phone) without scrolling the
  page, the canvas covers the playing video exactly and lets clicks through,
  the cue is drawn once with its italics, with the video element itself made invisible the shaded,
  moving picture is still on screen, switching to Anime4K A works, the pick is remembered, and Off
  removes the canvas. Run: `sh web/e2e-mocked/run.sh <dist> <node_modules volume> shaders.audit.ts`.

Not verified: a real GPU (frame times, phones, Intel/AMD/Apple drivers), Firefox and Safari, a real
H.264 film from a provider (the browser test plays a canvas stream), HDR sources, and how Anime4K's
output compares with mpv's on the same frame.

## 42. Another copy when a release fails (2026-11-09)

A release that cannot be streamed (missing articles, an archive that will not open, an indexer that
does not deliver) used to leave only "Back". Now:

- **Copies of one release.** The manual search lists a release found on several indexers once
  (indexer-proxy.md §8.7, `merge`). Play sends the other copies as `alternates` (at most 4) with
  `POST /api/v1/stream`; the session fetches them in turn when a file does not arrive or is not an
  NZB. A copy whose link expired or that is not Usenet is skipped, not refused.
- **"Try another copy".** The failed view of a stream started from the search offers it.
  `POST /api/v1/stream/{id}/another` with `{search, row, tried}` looks in that search for another
  release of the same film or episode: Usenet, with a link, the same `suggest::item_key` (title
  letters and digits plus `S01E02` or the year), not a row already tried and not a copy of one
  (same title words). The same resolution comes first, then the newest. Up to 3 candidates are
  fetched and checked with the grab completeness check (indexer-proxy §5.8, verdicts remembered as
  there); the first that is not clearly incomplete starts, and only then is the failed stream
  stopped. Answers: 200 `{stream, row}`; 404 `no_other_copy`, `search_gone` or a gone stream; 400
  when the name says no film or episode.
- **The browser** remembers, for the tab only, which search and row each stream came from and the
  rows tried since (`predatarr.watch.origin.v1` in sessionStorage: ids and numbers, never a name,
  cleared with the other session traces at sign-out). Streams from the NZB library or an own NZB
  have no origin and no button.
- **Names.** The fetches go through the manual grab path (request log without names), the logs
  carry counts only ("a stream moved to another copy", fetched/incomplete).

Tests: `search_store` (merging), `stream_another` (candidates), `tests/stream_api.rs`
(`try_another_copy_moves_a_failed_stream_to_another_release_of_the_film`,
`a_start_falls_back_to_another_indexers_copy_when_the_first_file_is_no_nzb`), web `origin.test.ts`,
`WatchPage.test.tsx`, `Search.test.tsx`. Not verified against real indexers listing one post under
slightly different names, or against a real provider.

## 43. The place and the watched mark per film or episode (2026-11-09)

`resume_key` used to be a keyed digest of the release name, so another release of the same episode
started at 0 and unwatched. Now:

- `ready.resume_key` (and a file's `resume_key` in a release's list) is
  `tag("stream-item", suggest::item_key(name))` when the name says which film or episode it is
  (title letters and digits plus `S01E02`, a range or a date, or the year); otherwise the old
  per-release digest. A whole season (`S01` alone) has no one episode and keeps the per-release key.
- `ready.copy_key` is the release's own digest (the old key). Subtitle timing and the picture
  shader stay per release under it: another release has its own timing.
- **Old places and marks.** The first time a user opens a release again (or lists a pack's files),
  what was saved under the release's digest moves to the film's or episode's key, unless something is
  saved there already (`db::positions::adopt`; once per user, key pair and process, so polling writes
  nothing). The browser's own copy is read under the old key too while the server knows nothing
  newer. A mark saved for release A only reaches release B once A has been opened again: the server
  never stored names, so it cannot work out A's film by itself.
- The manual search shows "Watched" on rows whose film or episode this user marked watched (one
  query per page, digests only).
- Keys stay keyed digests; nothing named is stored or logged.

Tests: `suggest` (`item_keys_…`), `tests/stream_api.rs`
(`the_place_and_the_watched_mark_belong_to_the_film_not_the_release`), web `WatchPage.test.tsx`.
Not verified: names of real releases that parse differently between two releases of one episode
(a film named without its year keeps a per-release key; a title spelled differently gives another
key).

## 44. A picture over the seek bar (2026-11-12)

Pointing at the seek bar showed the time and the chapter and no picture, so finding a scene meant
seeking and waiting, each time for a whole segment from Usenet. Now the skin's thumbnail box shows
the picture of the moment under the pointer.

### 44.1 Decisions

- **The browser makes the picture.** The server remuxes and has no H.264, HEVC, AV1 or VP9 decoder;
  a decoder for four codecs on the server, for a thumbnail, is not worth its size and risk. The
  browser that plays the film can decode it.
- **One keyframe per picture.** `GET /api/v1/stream/{id}/preview/<n>.m4s` answers with a media
  segment that holds the keyframe segment `n` starts with and nothing else (no other frame, no
  sound). The page appends it after the video-only `init.mp4` to a source buffer of a `<video>`
  that is not in the page, seeks to it, draws it on a canvas at most 384 pixels wide and keeps the
  JPEG as a `data:` URL (the Content-Security-Policy has `blob:` for media and not for pictures).
  A picture is therefore the start of the segment under the pointer, up to about 6 s before the
  moment itself, as storyboards of other players are.
- **The stream is ended after its one picture** (`endOfStream()`, 2026-11-13). An H.264 or HEVC
  decoder holds a picture back until the pictures that may be shown before it have come; with one
  picture in the buffer and the stream still open, Chrome never ends the seek and no picture is
  drawn (AV1 and VP9 hand theirs out at once, which is why the first probe saw nothing). Taking the
  picture out of the buffer for the next one opens the source again. A decode that fails throws
  its source away, so the next picture starts with a new one.
- **What it reads from Usenet.** Matroska: the cluster the segment's cue points at (the keyframe is
  its first video block; up to 8 clusters are read before giving up), not the whole segment. MP4
  and MOV: the one sample. MPEG-TS, AVI and FLV have no index that finds one frame cheaper than the
  segment, so there the segment's video is built and cut to its first frame: the browser still
  loads one picture, the server reads what a seek there would read.
- **Not offered** (`ready.previews` is false, the route answers 404): a file unpacked in sequence
  (compressed RAR, 7z, ZIP: a picture far ahead would unpack everything before it and throw the
  film's own decoder back), and video the server converts to H.264 (§17: one picture would cost the
  conversion of its segment). A browser without Media Source for the codec shows no picture either
  (a film played under another name by "Try anyway" among them); nothing is said about it.
- **Beside the film.** A preview is read with `vfs::read::aside`, a task-local mark the article
  layer looks at: the read asks for its articles at read-ahead priority (it never takes a
  connection kept for a read the player waits on), it does not move the read-ahead window (so the
  film's prefetches are not stopped and none start where the pointer was), and an article it cannot
  have fails the preview alone: no gap is counted against the film, nothing is zero-filled. A
  preview is not kept in the session's segment cache, is not a served segment
  (`counters.previews_served` counts them for the AI API), may take 10 s, and two are read at once
  in the whole process. The serving cap (§36) and a provider's quota (§37) count its bytes like any
  other.
- **Nothing before the pointer rests.** The page asks 200 ms after the pointer stopped on a
  segment, one request at a time; moving on aborts it (the articles already asked for still land in
  the article cache, so coming back is quick). The last 120 pictures are kept in memory for the
  life of the player. A film nobody points at costs nothing: the cues of the track below are
  written when the player starts, from one more load of the media playlist.
- **In the skin's own box.** Video.js shows a thumbnail when the film has a metadata text track
  labelled `thumbnails`, and lets the image be drawn by the page (`renderThumbnail`). The page adds
  that track with one cue per segment (`seekpreview:<n>`), and draws the image of the cue it is
  handed: the box, its place over the pointer, its size in full screen and on a phone, the spinner
  while a picture is made and the time and chapter under it stay the skin's. A second player
  engine (hls.js on the same playlist) was rejected: it loads whole segments with sound and keeps
  its own buffer. A picture made by the server was rejected above. WebCodecs was rejected for now:
  it needs the codec's configuration cut out of the sample entry per codec, and it decodes exactly
  what Media Source decodes.
- **The cues are kept, not written once** (2026-11-13, `tracks.ts` `keepCues`, shared with the
  chapters of §39). hls.js empties every text track of the element when it loads a playlist, so
  after a switch to another sound track or a recovery the thumbnails track had no cue and the skin
  showed no picture for the rest of the film. They are written again when the element starts on a
  source and they are found gone.
- No setting: a preview happens only on a rested pointer and costs one article in the common
  formats.

### 44.2 Parts

- `remux::segmenter`: `StreamBackend::keyframe(n)` (default: the segment's video cut to one sample;
  Matroska and MP4 read only the frame), `Stream::preview(n)`, `Stream::previews()`.
- `vfs::read::aside` / `is_aside`, read by `vfs::article_file`.
- `stream::session`: `Session::preview`, `ready.previews`, `counters.previews_served`.
- `http::routes::stream::seek_preview`: the owner's session or 404, `<n>.m4s` with digits only,
  `Range`, `Cache-Control: private, max-age=3600`, never compressed.
- `web/src/pages/watch/seekPreview.ts` (segment starts from the playlist, the pictures kept, the
  decoder, the requests) and `SeekPreview.tsx` (the track, the image the skin draws).

### 44.3 Tests

- `remux::segmenter` (`a_preview_is_the_first_picture_of_its_segment_in_every_container`,
  `a_preview_reads_its_picture_and_not_its_segment`, `video_the_server_converts_has_no_previews`),
  `vfs::article_file` (`a_read_beside_the_film_leaves_the_read_ahead_and_the_gaps_alone`),
  `tests/stream_api.rs` (`a_seek_preview_is_one_picture_for_its_owner_and_no_part_of_the_playing`,
  `previews_are_not_offered_where_one_picture_costs_too_much`).
- Web: `seekPreview.test.ts`, `SeekPreview.test.tsx`.
- A real browser against the demo server: `docs/specs/streaming-probe/seek.cjs` (README, step 3k).

### 44.4 What the probe showed, and what nothing has shown yet

2026-11-12, Chromium of the pinned Playwright image against the demo server, a two-minute AV1 film
whose frames say their time (`seek_film.sh`), as Matroska and as MP4, 30 checks each, all passed: the
pictures at 51%, 82% and 26% of the bar are the first frames of segments 15, 24 and 7 (60 s, 96 s,
28 s read from the pictures), one request each; nothing is loaded before the pointer rests, by a
pointer sweeping over the bar, or for a picture made before; the film's own segments are loaded in
order meanwhile and no gap is counted; a press still seeks; the box stays inside the player at both
ends, on a 390 pixel wide page and in full screen; no Content-Security-Policy violation.

The first run with WebGL drawing (`--use-angle=swiftshader`) made the first picture black: `seeked`
came before the frame could be drawn. The decoder now waits for `requestVideoFrameCallback` (250 ms
at most) and draws a black picture again up to five times, 50 ms apart, before believing it; the
probe's second browser checks that.

2026-11-13: an H.264 film in MP4 and an HEVC film in Matroska showed no picture
while the server counted the previews as served. The same film as H.264 with B-frames
(`seek_film.sh` with `CODEC=h264`) in Google Chrome (the pinned image plus `playwright install
chrome`) failed at the first picture, "seeked" never came. With the stream ended after the picture
all 30 checks pass in Chrome for Matroska and MP4, the AV1 film still passes in the image's Chromium,
and Firefox of the image shows the H.264 pictures too (it did before: its decoder does not wait).
The same day, the two-sound film of the demo in Chromium: 2 cues before a switch to the other sound
track and none after it; with the cues kept, 2 after it (`player.cjs` checks that now).

Not verified: a real provider (how long a picture takes there, and that the film's buffer does not
suffer on a slow line); HEVC in a browser (no browser in a container decodes it; the decoder is the
browser's own, and it waits for the same reason H.264's does); Safari and an iPhone (`ManagedMediaSource`, and whether
a `<video>` outside the page decodes there); Firefox; a finger dragging on a real phone (the skin
marks its box `data-dragging`, which the page treats like a pointer); 10-bit and HDR pictures on a
canvas; how much a keyframe of a real 4K film weighs.

## 45. How long a viewer waits (2026-12-22)

Three waits matter: from Play to the first picture, from a seek to the picture there, and the buffer
running dry. The diagnostics (§13) showed where they came from: a start could spend
nearly all of its time on RAR volumes; the fetcher downloaded more than twice what was read of the
films; connections were closed in the middle of articles by the hundred; and stopped streams still
counted segments as being built.

### 45.1 What was wrong, and what is done instead

- **Volumes one after another.** Each volume's headers were read when the one before was done, and the
  read of its last block (one more article) said only that another volume follows. Now the first volume
  is read alone, because it settles the password, and the others 32 at once; a volume whose file goes
  on in the next one is not read further. Its first article is there from the probing, so a set costs
  one article more than its number of volumes.
- **Header reads started a read-ahead.** Every small read, an archive's header among them, had the next
  eight articles fetched, and the jump to the next header stopped them half way, connection included.
  The window now moves with a read of 64 KiB or more, or one that goes on into the next article.
- **Articles downloaded twice.** A read that found its article being prefetched started a second
  download, because the first ranked behind the read-ahead. The running fetch is moved up instead
  (`fetch::Ticket`): it leaves the queue of the read-ahead and waits out a provider's pause as a read
  does.
- **Transfers thrown away.** Stopping an article half way closes its connection, and the next request
  pays for a new one: TCP, TLS and login, five round trips. A fetch that is no longer wanted is stopped
  while it queues or in the first half of the time an article usually takes; one past that goes on into
  the cache, for 2 s at most.
- **A segment was fetched piece by piece.** Matroska is read cluster by cluster, and every cluster
  waited for its own articles. A segment's place in the file is known (`StreamBackend::span`), so all of
  its articles are asked for at once (`ReadAt::warm`), across volumes too.
- **The next segment was read to find the end of this one.** The cluster the next segment starts in may
  hold sound of this one, and was read whole: a second segment's worth for every seek. Its start is
  read (about 1.25 s of film at the segment's own rate, at least 512 KiB, then four times as many) until
  the keyframe and sound 500 ms past the boundary were seen. A seek preview reads the start of its
  cluster the same way.
- **Nothing was fetched ahead but eight articles of one file.** They ended with the volume, and in a
  high-bitrate film they are a second of it. The segments after the one asked for are fetched now
  (`Session::fetch_ahead`): one after a seek, twice as many with each segment played in a row, up to
  24 MB and always at least one. The segment a seek goes to and the one after it have the line to
  themselves until they are there. A seek drops what has not begun. The first segment, and the one where
  the viewer stopped last time, are fetched as soon as the stream is ready.
- **The check stood in front of the opening.** The first look at the articles (§11) and the reading of
  the index run side by side. A release that fails the check is refused as before. The rest of the
  check waits 3 s, so it neither takes connections from the first picture nor measures a busy line.
- **Sound before a seek.** Converted sound needs the last frames before the segment, which were read
  after it; both are read together.
- **A slow connection held up the film.** A segment needs all its articles. One a read waits for that
  takes four times as long as usual, and at least a second, is asked for once more on another
  connection, unless the connections are busy (`fetch.hedged` in the AI API).
- **Idle connections.** They were given up after 20 s, so a seek after a pause paid for new ones, but
  only when somebody looked: until then they stayed open and counted against the account. They are kept
  for 60 s, closed when that is over, and looked at before use, since the server may have hung up.
- **Decoding.** Removing the dot-stuffing, decoding yEnc and the checksum went byte by byte. They look
  for the bytes that matter (`memchr`) and use the processor's checksum instructions (`crc32fast`, which
  the pictures already brought along).
- **The player started three times.** It was a `React.lazy` component, which React mounts in a render it
  may throw away and begin again when the page changes meanwhile. Video.js starts loading while it
  renders, so every attempt left an engine behind and fetched the playlist anew (seen in the browser:
  three engines and three requests at every start). The page now waits for the code itself
  (`usePlayerCode`) and mounts the player in an ordinary render, once.
- **One round trip after another.** Master playlist, media playlist, init segment and first segment were
  asked for in turn, once the player was there. The page asks for all four with `<link rel=preload>` as
  soon as it knows that the film starts now, and the browser hands them to hls.js. Not while the page
  asks whether to go on where the viewer stopped: another file of the release plays under the same
  addresses. A film that is resumed preloads all but the segment, whose number is only in the playlist
  (the server has its articles by then).
- **The page's own waits.** It asked every 500 ms whether the stream was ready; now every 150 ms for the
  first 5 s. Play fetches the player's code at once, the answer to the start fills the page, and hls.js
  asks for the first segment while the browser sets up its buffers.

Rejected: reading only the start of a second segment to measure the reorder shift (a cut row of frames
measures too much; the first segment alone is enough, §8.3); more than 24 MB ahead (it is lost with a
seek, and a full line gains nothing from more).

### 45.2 Measured

`examples/stream_perf.rs`: the real session, fetcher, pools and remuxers against the mock news server
behind a simulated line, segments asked for as hls.js does. Two providers with 20 and 10 connections,
30 ms away, 2.5 MB/s per connection, 40 MB/s in all; one article takes about 330 ms there, so nothing
that is not at hand can be quicker. Old and new code one after the other on the same machine,
2026-12-22, milliseconds, medians for the seeks:

| | 8 Mbit/s MP4 in 32 RAR volumes | 8 Mbit/s MKV | 40 Mbit/s MKV |
|---|---|---|---|
| Play to the first segment | 8,581 → 1,777 | 2,338 → 1,474 | 5,730 → 2,993 |
| 60 s of buffer after it | 4,594 → 1,755 | 4,913 → 1,748 | 19,650 → 9,971 |
| Seek | 391 → 347 | 1,212 → 342 | 1,908 → 73 (longest 2,999 → 1,490) |
| Segment after a seek | 404 → 343 | 720 → 336 | 2,339 → 935 |
| Dragging the slider over three places | 372 → 220 | 938 → 214 | at hand either way |
| Seek after a pause of 35 s | 829 → 342 | 1,341 → 341 | at hand either way |

With one connection in six twenty times slower (RAR film): start 136.7 s → 3.2 s, seek 5,992 → 353.
On a slow line (6 MB/s, 10 connections, 50 ms away, RAR film): start 17.9 s → 6.2 s, 60 s of buffer
16.6 s → 10.0 s, dragging 1,920 → 1,279, a seek the same (1,294 and 1,318: the line is the limit).
Decoding an article (717 kB): 8.2 ms → 2.0 ms of one core.

The same bytes: every segment with and without sound, every preview and every subtitle document of ten
films (ffmpeg and mkvmerge, B-frames, sound that lags the picture by 0.7 s, 1 s and 5 s clusters,
`SUMS=` of the example) have the same checksums from the old code and the new.

In Chromium (`docs/specs/streaming-probe/start.cjs`, a link with 40 ms delay, the AV1 film of
`seek_film.sh`), old server and page against new, twice each in turn: first start 2,074 and 1,880 →
951 and 966; later starts 842 and 768 → 599 and 509; seek 558 and 480 → 168 and 158. The old page asked
for the master playlist three times at every start, the new one once. Firefox, without the delay, the new
server with the old page and the new: 1,017 → 413, every file once.

Not verified: a real provider (its articles' latency, how it takes connections that are closed in the
first half of an article after a seek), Safari (a preload it does not hand over would be loaded twice),
a real phone.
