# Streaming probes

Runnable checks of the streaming feature against independent software, kept so they can be repeated.
Everything runs in throwaway containers (`--rm`, capabilities dropped); nothing is installed on the host.

All of them talk to the demo server (`examples/stream_demo.rs`): the real router with an in-memory
database, a mock Newznab indexer offering an AV1+FLAC film, the same with two audio tracks (FLAC, Opus) and a
subtitle (`player.cjs`), and an H.264+AAC/AC-3 film (with a subtitle track), and a mock news server behind TLS holding both.

```sh
# 1. The GUI (once per change to web/): build into a directory with the pinned Playwright image.
mkdir -p web/node_modules /tmp/nm /tmp/webdist
docker run --rm -u 0:0 --cap-drop ALL --security-opt no-new-privileges \
  -v $PWD:/src:ro,Z -v /tmp/nm:/src/web/node_modules:Z -v /tmp/webdist:/out:Z -w /src/web \
  -e npm_config_cache=/tmp/npmcache -e HOME=/tmp \
  mcr.microsoft.com/playwright:v1.64.1-noble@sha256:7852dc5a7d72f5fe458a597d690f6c42fbc8e9e26ddfa95f8e6ef552558d9bbf \
  sh -c 'corepack pnpm install --frozen-lockfile --reporter=silent && node node_modules/vite/bin/vite.js build --outDir /out --emptyOutDir'

# 2. The demo server (prints one READY line with the address and the admin login).
docker run -d --name stream-demo --network host -u 0:0 --cap-drop ALL --security-opt no-new-privileges \
  -v $PWD:/src:Z -w /src -v predatarr_cargo-home:/cargo -v predatarr_cargo-target:/target \
  -v /tmp/webdist:/dist:ro,Z -e CARGO_TARGET_DIR=/target/demo -e DEMO_PORT=18797 -e WEB_DIST=/dist \
  predatarr-dev:local cargo run -q --example stream_demo

# 3a. Real browser: log in, search, press Play, watch, seek, leave (Chromium from the Playwright image).
mkdir -p /tmp/shots
docker run --rm --network host --cap-drop ALL --security-opt no-new-privileges -u 0:0 \
  -v $PWD/docs/specs/streaming-probe:/e2e:ro,Z -v /tmp/nm:/nm:ro,Z -v /tmp/shots:/shots:Z -e NODE_PATH=/nm \
  mcr.microsoft.com/playwright:v1.64.1-noble@sha256:7852dc5a7d72f5fe458a597d690f6c42fbc8e9e26ddfa95f8e6ef552558d9bbf \
  node /e2e/play.cjs

# 3c. The Video.js player (spec 12.3): audio menu and switch (position, paused, speed and caption
#     track kept), the Content Security Policy, a phone-sized touch session. Exit code 1 on a failed check.
#     Same docker run as 3a with `node /e2e/player.cjs`; /tmp/nm needs the web node_modules (pnpm install).

# 3d. The steps and the details on the watch page (spec 19), with screenshots in /tmp/shots.
#     Same docker run as 3c with `node /e2e/steps.cjs`. Restart the demo first: one stream per user.

# 3e. Downloading the video (spec 20): the saved file, its name, the film playing on.
#     Same docker run as 3c with `node /e2e/download.cjs`. Restart the demo first: one stream per user.

# 3f. Posters of the NZB Library: a frame while paused, in full screen and on stopping, an uploaded file,
#     the list, a phone. Same docker run as 3c with `node /e2e/poster.cjs`. Restart the demo first.

# 3g. Subtitles while streaming (spec 10): the default track shows by itself at the right time, after a
#     seek too, a zlib-compressed ASS track, and no second read of the film. The film comes from the real
#     mkvmerge (subs_film.sh, its header has the docker run); start the demo with
#     `-v <dir>:/film:ro,Z -e DEMO_FILM=/film/subs_film.mkv`. Same docker run as 3c with
#     `node /e2e/subtitles.cjs`. Restart the demo first: one stream per user.
#     `-e DEMO_ARTICLE_MS=300` makes every article that slow, for what only a slow provider shows.

# 3g. AC-3 sound in a browser without an AC-3 decoder (spec 21): the tone measured after the decoder, before
#     and after a seek. Same docker run as 3c with `node /e2e/ac3.cjs`. Restart the demo first.

# 3i. E-AC-3 sound (spec 28): the same probe with the Dolby Digital Plus film. Start the demo with
#     `-e DEMO_EAC3=1` and run the browser step with `-e FILM=EAC3 ... node /e2e/ac3.cjs`. Restart the demo first.

# 3j. DTS sound (spec 26): the same probe with the DTS film (5.1 DTS at 768 kbit/s in MKV, ffmpeg's dca encoder).
#     Start the demo with `-e DEMO_DTS=1` and run the browser step with `-e FILM=DTS ... node /e2e/ac3.cjs`.
#     2026-11-04, Chromium of the Playwright image: no `dtsc` in Media Source, the player asks for the
#     converted track, the 440 Hz tone comes out at 441 Hz (-41 dB), and again after a seek into the next
#     segment (441 Hz, -36 dB), one entry in the audio menu, no CSP violation, no console error. Restart the
#     demo first.

# 3h. The files of a release (spec 22): a shelf of a book, pictures and files nobody opens is listed, a
#     picture opens and steps on, the book is read as text, and of two films the second is picked from the
#     list. Same docker run as 3c with `node /e2e/files.cjs`. Restart the demo first.

# 3k. The picture over the seek bar (spec 44): a rested pointer gets the picture of the segment under it
#     (the film's frames say what time they are, so the script reads the picture), a passing pointer loads
#     nothing, a picture is loaded once, the film plays on in order, the box stays inside the player on a
#     phone-sized page and in full screen, and in a second browser that draws with WebGL the first picture
#     is not black and the box is above a picture shader. The film comes from seek_film.sh (its header has
#     the docker run); start the demo with `-v <dir>:/film:ro,Z -e DEMO_FILM=/film/seek_film.mkv` (or
#     `seek_film.mp4`: the same frames in MP4). Same docker run as 3c with `node /e2e/seek.cjs`.
#     The Chromium of the image has no H.264, and H.264 is where a lone picture is held back by the
#     decoder: make the film with `-e CODEC=h264` (seek_h264.mkv/.mp4) and run the script with
#     `-e BROWSER=firefox`, or with `-e CHANNEL=chrome` in an image built from the pinned one plus
#     `RUN npx --yes playwright@1.64.1 install chrome` (a throwaway image: remove it afterwards).

# 3l. How long a viewer waits (spec 45). In the browser, from the click on Play to the first moving
#     picture and from a seek to the picture there, over a link with a delay: start the demo as in 3k with
#     `-e DEMO_LINE=30,2500,40000` (a provider 30 ms away, 2.5 MB/s per connection, 40 MB/s in all), then
#     the same docker run as 3c with `node /e2e/start.cjs`. On the server alone, for a film in 32 RAR
#     volumes and as Matroska: `cargo run --example stream_perf` (its header has the settings), in an
#     optimised build and with two versions of the code one after the other on the same machine.

# 3b. ffmpeg's own HLS demuxer over real HTTP: every frame of both releases, both audio tracks.
docker run --rm --network host --cap-drop ALL --security-opt no-new-privileges -u 0:0 \
  -v $PWD/docs/specs/streaming-probe:/p:ro,Z alpine:3.22 sh /p/hls_check.sh

# 4. Remove what was created.
docker rm -f stream-demo
```

## What they showed (2026-10-29)

- **Browser (Chromium 1.64 build):** both releases play at 320x180, the whole film is buffered, a seek
  into the second segment and back keeps playing, the burned-in timecode matches the player's clock,
  leaving the page stops the stream, no console errors. The first run found a real defect the unit
  tests could not: the Content Security Policy blocked the `blob:` URL MediaSource plays from
  (spec section 9.4).
- **ffmpeg 6.1.2:** decodes all 130 frames of each release with no warnings (the only message is that
  its HLS demuxer cannot use WebVTT renditions, which browsers can). A lone init segment plus one
  media segment decodes by itself (34 frames).
- **Seeking with ffmpeg is not a valid probe:** `ffmpeg -ss 4.5 -i <fMP4 HLS>` returns no frames and
  "partial file", and it does exactly the same for the HLS fMP4 that ffmpeg itself writes from the same
  file (`ffmpeg_seek_reference.sh`). Seeking is therefore verified in the browser (`play.cjs`).

## What `player.cjs` showed (2026-10-30, Video.js 10.2.0 with hls.js 1.6.19)

- Real Chromium plays the AV1 release through the packaged skin; seeking, leaving the page (the
  stream stops) and the H.264 refusal page behave as with the old player (`play.cjs` is unchanged).
- Audio switch while playing: the other playlist loads and playback continues within a second of the
  same place, speed 1.5x and the English caption track are kept; while paused it stays paused at the
  same position.
- Content Security Policy: the player injects one inline stylesheet (the spinner keyframes). It is
  allowed by its hash only (`style-src-elem`, spec 9.4); the script fails on any violation, so a
  Video.js update that changes that text shows up here.
- Phone (390x844, touch): the player is 16:9 and fits, no sideways scrolling, the audio button is a
  44 px target below the skin's own top-right buttons, and the audio menu opens as a sheet whose
  items nothing covers (found by this script: the first layout put the button under the skin's
  picture-in-picture/full-screen pill and let the page's flex column stretch the player).
- Not covered here: resume (it needs a position of 15 s or more and 30 s before the end, the demo
  films last 6 s; unit tests check that the start position reaches the engine), Cast/AirPlay.

## The manual search page (`search.cjs`, 2026-10-30)

Same demo server and `docker run` as `player.cjs` (`node /e2e/search.cjs`). The demo indexer now serves
344 releases in pages of 100 (4 real playable ones and 340 synthetic ones with every resolution, source,
codec and group), honouring `offset` and `limit` and reporting `total`, like a real indexer. The script
checks in a real Chromium that all 344 are collected (4 pages), that the table pages (50 a page, 7
pages, 100 a page and a last page of 44), sorts by size both ways, applies a text query with an
exclusion and a facet filter on the server (88 releases at 1080p), clears the filters, and keeps its
view over a visit to a stream and back; then, on a 390 px phone, that the page does not scroll sideways
and the row actions are touch-sized. Also: no CSP violation or console error.

## The AC-3 decoder against ffmpeg (spec 21)

```sh
# Random valid streams and this decoder's 16-bit output (gen<n>.ac3, gen<n>.ours).
docker run --rm -u 0:0 --cap-drop ALL -v $PWD:/src:Z -v /tmp/gen:/out:Z -w /src -v predatarr_cargo-home:/cargo \
  -v predatarr_cargo-target:/target -e CARGO_TARGET_DIR=/target/ac3 -e AC3_OUT=/out -e AC3_COUNT=240 \
  predatarr-dev:local cargo test --lib write_generated_streams -- --ignored
# ffmpeg's output for each, written beside them; compare the two after moving ffmpeg's channel order
# to the stream's (L C R Ls Rs LFE). The fixtures in tests/fixtures/ac3 are streams 47 to 54 with
# AC3_FIRST=47 AC3_COUNT=8 AC3_FRAMES=3, made the same way.
docker run --rm --network none -u 0:0 -v /tmp/gen:/g:Z --entrypoint sh predatarr-e2e-media:local \
  -c 'for f in /g/*.ac3; do ffmpeg -v error -y -f ac3 -i $f -f s16le -c:a pcm_s16le ${f%.ac3}.s16; done'
```

2026-11-01, ffmpeg 8.1.3: 238 of 240 streams within 1/32768 everywhere; ffmpeg refuses a frame in each of
the other two ("error in bit allocation"). The whole path, MKV to fMP4 with FLAC and back through ffmpeg,
gives 74 dB against ffmpeg's own decode of the same AC-3 (the difference is the dither); the sample count
is the same.

## The MP3 decoder against ffmpeg (spec 23)

```sh
# The streams and ffmpeg's decode of each (tests/fixtures/mp3/<name>.mp3 and .s16).
docker run --rm --network none -u 0:0 -v $PWD/tests/fixtures/mp3:/o:Z --entrypoint sh \
  predatarr-e2e-media:local /o/gen.sh
# The converted FLAC of four of them (m1_44k_joint, m1_44k_mono, m2_22k_stereo, m25_8k_mono).
docker run --rm -u 0:0 --cap-drop ALL -v $PWD:/src:Z -v /tmp/mp3flac:/out:Z -w /src -v predatarr_cargo-home:/cargo \
  -v predatarr_cargo-target:/target -e CARGO_TARGET_DIR=/target/mp3 -e MP3_OUT=/out \
  predatarr-dev:local cargo test --lib writes_flac_files_for_ffmpeg -- --ignored
# ffmpeg's FLAC decoder reads them; compare with ffmpeg's decode of the MP3 (<name>.s16 beside them).
docker run --rm --network none -u 0:0 -v /tmp/mp3flac:/g:Z --entrypoint sh predatarr-e2e-media:local -c '
  for n in m1_44k_joint m1_44k_mono m2_22k_stereo m25_8k_mono; do
    ffmpeg -v error -y -i /g/$n.flac -f s16le -c:a pcm_s16le /g/$n.flac.s16
    od -An -v -td2 -w2 /g/$n.flac.s16 > /g/a.txt; od -An -v -td2 -w2 /g/$n.s16 > /g/b.txt
    paste /g/a.txt /g/b.txt | awk -v n=$n "{d=\$1-\$2; if(d<0)d=-d; if(d>m)m=d} END{print n, m+0}"
  done'
```

2026-11-02, ffmpeg 8.1.3 (libmp3lame): all 13 streams are within 2/32768 of ffmpeg's decode, and
the four converted files decode with the same sample counts and at most 1/32768 apart. Three things
the comparison found, all fixed: the crate the tables came from had MPEG-2 band rows that were
MPEG-1's repeated (every 22.05, 24 and 16 kHz stream was noise), and short blocks at 8 kHz end
their first Huffman region after 72 lines, not 36, and (from the intensity streams) the last
band takes its predecessor's intensity position, not a fixed centre.

## The DTS decoder against ffmpeg (spec 25)

```sh
# Streams from ffmpeg's dca encoder and ffmpeg's decode of each (tests/fixtures/dts/<name>.dts and .s16).
docker run --rm --network none -u 0:0 -v $PWD/tests/fixtures/dts:/o:Z --entrypoint sh \
  predatarr-e2e-media:local /o/gen.sh
# Random valid core frames (gen<n>.dts); the 32 fixtures are streams 0 to 31 with DTS_FRAMES=3,
# and those from 24 on (DTS_FIRST=24) use ADPCM and high frequency VQ.
docker run --rm -u 0:0 --cap-drop ALL -v $PWD:/src:Z -v /tmp/dts:/out:Z -w /src -v predatarr_cargo-home:/cargo \
  -v predatarr_cargo-target:/target -e CARGO_TARGET_DIR=/target/dts -e DTS_OUT=/out -e DTS_COUNT=120 \
  predatarr-dev:local cargo test --lib codec::dts::tests::write_generated_streams -- --ignored
# ffmpeg's 32-bit float decode of each (the fixtures use -f s16le -c:a pcm_s16le instead), then compare.
docker run --rm --network none -u 0:0 -v /tmp/dts:/g:Z --entrypoint sh predatarr-e2e-media:local \
  -c 'for f in /g/*.dts; do ffmpeg -v error -y -f dts -i $f -f f32le -c:a pcm_f32le ${f%.dts}.f32; done'
docker run --rm -u 0:0 --cap-drop ALL -v $PWD:/src:Z -v /tmp/dts:/out:Z -w /src -v predatarr_cargo-home:/cargo \
  -v predatarr_cargo-target:/target -e CARGO_TARGET_DIR=/target/dts -e DTS_OUT=/out -e DTS_COUNT=120 \
  predatarr-dev:local cargo test --lib codec::dts::tests::compare_generated_streams -- --ignored --nocapture
# What a file of frames decodes to (DTS_FILE), e.g. an ffmpeg stream made with -dca_adpcm 1.
docker run --rm -u 0:0 --cap-drop ALL -v $PWD:/src:Z -v /tmp/dts:/out:Z -w /src -v predatarr_cargo-home:/cargo \
  -v predatarr_cargo-target:/target -e CARGO_TARGET_DIR=/target/dts -e DTS_FILE=/out/ad.dts \
  predatarr-dev:local cargo test --lib codec::dts::tests::probe_file -- --ignored --nocapture
```

2026-11-03, ffmpeg 8.1.3: see spec 25.5 for the numbers and the three findings (synthesis scale, 128-fold LFE
order, sum/difference after the filter bank).

## The E-AC-3 decoder against ffmpeg (spec 28)

```sh
# The tables come from the text of the standard (docs/specs/streaming-probe/eac3-tables.mjs, run in a
# container with the extracted text mounted; it writes src/codec/eac3/tables.rs).
# Streams from ffmpeg's own encoder and ffmpeg's decode of each (tests/fixtures/eac3/<name>.eac3 and .s16).
docker run --rm --network none -u 0:0 -v $PWD/tests/fixtures/eac3:/o:Z --entrypoint sh \
  predatarr-e2e-media:local /o/gen.sh
# Random valid streams (every tool of Annex E) and this decoder's 16-bit output (gen<n>.eac3, gen<n>.ours).
# EAC3_FRAMES=3 made the committed ones; EAC3_OFF is a mask of tools to leave out (1 coupling, 2 SPX, 4 AHT,
# 8 frame exponent strategies, 16 short blocks, 32 delta allocation, 64 transient data), for bisecting.
docker run --rm -u 0:0 --cap-drop ALL -v $PWD:/src:Z -v /tmp/gen:/out:Z -w /src -v predatarr_cargo-home:/cargo \
  -v predatarr_cargo-target:/target -e CARGO_TARGET_DIR=/target/eac3 -e EAC3_OUT=/out -e EAC3_COUNT=240 \
  predatarr-dev:local cargo test --lib codec::eac3::tests::write_generated_streams -- --ignored
# ffmpeg's output for each; compare the two files of each stream (16-bit, ffmpeg's channel order).
docker run --rm --network none -u 0:0 -v /tmp/gen:/g:Z --entrypoint sh predatarr-e2e-media:local \
  -c 'for f in /g/*.eac3; do ffmpeg -v error -y -f eac3 -i $f -f s16le -c:a pcm_s16le ${f%.eac3}.s16; done'
# 7.1: access units (independent 5.1 + dependent substream) as u<n>.eac3, and the substream 0 alone as u<n>_main.eac3.
# Shapes by n mod 3: 0 chanmap Ls Rs Lrs Rrs (ffmpeg agrees), 1 back pair only (ffmpeg contradicts itself), 2 a centre
# channel without a map (ffmpeg plays 5.1). Tool set from n / 3. EAC3_FRAMES sets the frames per stream.
# Run the same cargo container with: EAC3_COUNT=45 ... write_program_streams -- --ignored, then ffmpeg as above
# (ffmpeg's s16 for u<n>.eac3 has 8 channels in FLAC's order, 6 for shape 2), then this converter against it:
#   EAC3_OUT=/out EAC3_NAMES=u0,u3 [EAC3_CHANNELS=6] cargo test --lib remux::audioconv::tests::program_streams_against_ffmpeg -- --ignored --nocapture
```

Results are in spec 28.4. ffmpeg cannot decode the half rates (fscod2) and says "Reduced sampling rate is not
implemented" even when only muxing them, so those streams only compare with themselves (tests read the same bits
as the full rate).
