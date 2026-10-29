# Streaming probes

Runnable checks of the streaming feature against independent software, kept so they can be repeated.
Everything runs in throwaway containers (`--rm`, capabilities dropped); nothing is installed on the host.

All of them talk to the demo server (`examples/stream_demo.rs`): the real router with an in-memory
database, a mock Newznab indexer offering an AV1+FLAC film and an H.264+AAC/AC-3 film (with a subtitle
track), and a mock news server behind TLS holding both.

```sh
# 1. The GUI (once per change to web/): build into a directory with the pinned Playwright image.
mkdir -p web/node_modules /tmp/nm /tmp/webdist
docker run --rm -u 0:0 --cap-drop ALL --security-opt no-new-privileges \
  -v $PWD:/src:ro,Z -v /tmp/nm:/src/web/node_modules:Z -v /tmp/webdist:/out:Z -w /src/web \
  -e npm_config_cache=/tmp/npmcache -e HOME=/tmp \
  mcr.microsoft.com/playwright:v1.64.1-noble@sha256:7852dc5a7d72f5fe458a597d690f6c42fbc8e9e26ddfa95f8e6ef552558d9bbf \
  sh -c 'npm ci --no-audit --no-fund && node node_modules/vite/bin/vite.js build --outDir /out --emptyOutDir'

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
