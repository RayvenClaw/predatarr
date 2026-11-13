// The picture over the seek bar in a real Chromium (docs/specs/streaming.md §44), with the film of
// seek_film.sh (DEMO_FILM), whose frames say what time they are: a rested pointer gets the picture
// of the segment under it, a passing one loads nothing, a picture is loaded once, the film plays on
// and its read-ahead stays where it plays, the box stays inside the player on a phone and in full
// screen. Exit code 1 when a check fails.
const playwright = require("@playwright/test");
// BROWSER=firefox or webkit, CHANNEL=chrome (a Chrome with H.264, where the image has one).
const chromium = playwright[process.env.BROWSER || "chromium"];
const CHANNEL = process.env.CHANNEL || undefined;
const BASE = process.env.BASE || "http://127.0.0.1:18797";
const FILM = /Play Demo.Film.2020.1080p.WEB.AV1-LONG/;
const fails = [];
let duration = 0;
const check = (ok, what, extra) => {
  console.log(ok ? "ok  " : "FAIL", what, extra === undefined ? "" : JSON.stringify(extra));
  if (!ok) fails.push(what);
};

/** The second the marker of the film says a picture shows, read in the page from the thumbnail. */
const markerTime = (page) =>
  page.evaluate(async () => {
    const img = document.querySelector(".media-slider-thumbnail-image");
    if (!img || !img.src.startsWith("data:image/jpeg")) return null;
    await img.decode();
    const c = document.createElement("canvas");
    c.width = img.naturalWidth;
    c.height = img.naturalHeight;
    const g = c.getContext("2d");
    g.drawImage(img, 0, 0);
    // The band is the bottom ninth of the film (40 of 360 lines): read a line in its middle.
    const y = Math.round(c.height * (340 / 360));
    const row = g.getImageData(0, y, c.width, 1).data;
    let sum = 0;
    let n = 0;
    for (let x = 0; x < c.width; x += 1) {
      if (row[x * 4] > 160 && row[x * 4 + 1] > 160 && row[x * 4 + 2] > 160) {
        sum += x;
        n += 1;
      }
    }
    if (!n) return null;
    // Marker centre in film pixels (640 wide), 8 wide, 5 pixels a second.
    const centre = ((sum / n + 0.5) * 640) / c.width;
    return { t: (centre - 4) / 5, width: c.width, height: c.height, marker: n };
  });

const thumb = (page) =>
  page.evaluate(() => {
    const box = document.querySelector(".media-slider-thumbnail");
    const img = document.querySelector(".media-slider-thumbnail-image");
    const skin = document.querySelector(".video-skin");
    const r = box?.getBoundingClientRect();
    const s = skin?.getBoundingClientRect();
    return {
      loading: box?.hasAttribute("data-loading") ?? null,
      src: img?.getAttribute("src")?.slice(0, 22) ?? null,
      box: r ? [Math.round(r.left), Math.round(r.top), Math.round(r.right), Math.round(r.bottom)] : null,
      skin: s ? [Math.round(s.left), Math.round(s.top), Math.round(s.right), Math.round(s.bottom)] : null,
    };
  });

(async () => {
  const browser = await chromium.launch({ channel: CHANNEL });
  const ctx = await browser.newContext({ baseURL: BASE, viewport: { width: 1280, height: 900 } });
  const page = await ctx.newPage();
  const problems = [];
  page.on("pageerror", (e) => problems.push(e.message));
  const previews = [];
  const segments = [];
  page.on("request", (r) => {
    const p = /\/preview\/(\d+)\.m4s/.exec(r.url());
    if (p) previews.push(Number(p[1]));
    const s = /\/seg\/(\d+)\.m4s/.exec(r.url());
    if (s) segments.push(Number(s[1]));
  });
  await page.addInitScript(() => {
    window.__viol = [];
    document.addEventListener("securitypolicyviolation", (e) =>
      window.__viol.push(`${e.violatedDirective} ${e.blockedURI}`),
    );
  });
  await ctx.request.post("/api/v1/auth/login", {
    data: { username: "admin", password: "demo-password-123" },
    headers: { Origin: BASE },
  });
  await page.goto("/indexers/search");
  await page.getByPlaceholder("Search your indexers").fill("Demo Film");
  await page.getByRole("button", { name: "Search" }).first().click();
  await page.getByRole("button", { name: FILM }).click();
  await page.waitForURL(/\/watch\//, { timeout: 20000 });
  const id = /\/watch\/([^/?]+)/.exec(page.url())[1];
  const playing = () =>
    page.waitForFunction(
      () => {
        const e = document.querySelector("video[aria-label]");
        return e && e.currentTime > 0.8 && !e.paused;
      },
      null,
      { timeout: 40000 },
    );
  await playing();
  const info = await (await ctx.request.get(`/api/v1/stream/${id}`)).json();
  check(info.ready.previews === true, "the stream offers previews", info.ready.video_codec);
  const starts = await page.evaluate(async (id) => {
    const text = await (await fetch(`api/v1/stream/${id}/index.m3u8`)).text();
    const out = [0];
    for (const m of text.matchAll(/#EXTINF:([0-9.]+)/g)) out.push(out.at(-1) + Number(m[1]));
    return out;
  }, id);
  duration = starts.at(-1);
  check(starts.length > 10 && Math.abs(duration - 120) < 1, "the film has its segments", starts.length - 1);
  // The track that tells the skin there are thumbnails.
  const cues = await page.evaluate(() => {
    const v = document.querySelector("video[aria-label]");
    const t = Array.from(v.textTracks).find((t) => t.kind === "metadata" && t.label === "thumbnails");
    return t ? [t.mode, t.cues.length, t.cues[1]?.text] : null;
  });
  check(cues && cues[0] === "hidden" && cues[1] === starts.length - 1, "one cue per segment", cues);
  await page.waitForTimeout(1500);
  check(previews.length === 0, "nothing is loaded while nobody points at the seek bar", previews);

  /** The seek bar of a page: waking it, pointing at a share of it, waiting for the picture. */
  const on = (page) => {
  const slider = page.locator(".media-time-slider");
  const bar = async () => {
    // The bar hides when the pointer rests elsewhere: wake it first.
    const stage = await page.locator(".video-skin").boundingBox();
    await page.mouse.move(stage.x + stage.width / 2, stage.y + stage.height / 2);
    await page.mouse.move(stage.x + stage.width / 2 + 5, stage.y + stage.height / 2 + 5);
    await slider.waitFor({ state: "visible" });
    return slider.boundingBox();
  };
  const hover = async (fraction) => {
    const b = await bar();
    await page.mouse.move(b.x + b.width * fraction, b.y + b.height / 2, { steps: 4 });
    return fraction * duration;
  };
  const shown = () =>
    page.waitForFunction(
      () => {
        const box = document.querySelector(".media-slider-thumbnail");
        const img = document.querySelector(".media-slider-thumbnail-image");
        return box && !box.hasAttribute("data-loading") && img?.src.startsWith("data:image/jpeg") && img.naturalWidth > 0;
      },
      null,
      { timeout: 15000 },
    );
  return { bar, hover, shown };
  };
  const segmentOf = (t) => {
    let n = 0;
    while (n + 1 < starts.length - 1 && starts[n + 1] <= t) n += 1;
    return n;
  };
  const { bar, hover, shown } = on(page);

  // A pointer that sweeps over the bar and leaves loads nothing.
  const b0 = await bar();
  await page.mouse.move(b0.x + 5, b0.y + b0.height / 2);
  await page.mouse.move(b0.x + b0.width - 5, b0.y + b0.height / 2, { steps: 30 });
  await page.mouse.move(b0.x + b0.width / 2, b0.y - 300);
  await page.waitForTimeout(600);
  check(previews.length === 0, "a pointer that passes over the bar loads nothing", previews);

  // A pointer that rests gets the picture of the segment under it.
  for (const fraction of [0.51, 0.82, 0.26]) {
    const before = previews.length;
    const t = await hover(fraction);
    await shown();
    const m = await markerTime(page);
    const n = segmentOf(t);
    check(
      m !== null && Math.abs(m.t - starts[n]) < 0.75,
      `at ${Math.round(fraction * 100)}% the picture is the start of the segment under the pointer`,
      { pointer: Math.round(t * 10) / 10, segment: n, starts: starts[n], picture: m && Math.round(m.t * 10) / 10 },
    );
    check(m !== null && m.width <= 384 && m.marker >= 2, "the picture is small and not blank", m);
    const asked = previews.slice(before);
    check(asked.length === 1 && asked[0] === n, "one request, for that segment", asked);
    if (fraction === 0.51) {
      await page.waitForTimeout(350);
      await page.screenshot({ path: "/shots/seek-desktop.png" });
    }
  }
  const tip = await page.locator(".media-time-slider-value").first().innerText();
  check(/^\d+:\d\d/.test(tip), "the skin's own time stays under the picture", tip);

  // The same place again: the picture is there, nothing is loaded.
  const again = previews.length;
  await hover(0.51);
  await shown();
  await page.waitForTimeout(500);
  check(previews.length === again, "a picture is loaded once", previews.slice(again));

  // The film played on, and nothing of it was loaded where the pointer was.
  const at = await page.evaluate(() => {
    const e = document.querySelector("video[aria-label]");
    return { t: e.currentTime, paused: e.paused, ready: e.readyState };
  });
  check(!at.paused && at.t > 2 && at.ready >= 3, "the film plays on", at);
  // The player loads the film in order from the start; a preview must not make it jump.
  const jumps = segments.filter((n, i) => i > 0 && n !== segments[i - 1] && n !== segments[i - 1] + 1);
  check(segments.length > 0 && jumps.length === 0, "the film's own segments were loaded in order, none where the pointer was", jumps);
  const health = (await (await ctx.request.get(`/api/v1/stream/${id}`)).json()).ready;
  check(health.missing_articles === 0 && health.gap_bytes === 0, "no gap appeared", health.gap_bytes);

  // Pressing where the pointer is seeks there: the preview did not get in the way of the bar.
  const target = await hover(0.6);
  await page.mouse.down();
  await page.mouse.up();
  await page.waitForFunction(
    (t) => Math.abs(document.querySelector("video[aria-label]").currentTime - t) < 8,
    target,
    { timeout: 20000 },
  );
  check(true, "a press on the bar still seeks");

  // The box stays inside the player at both ends.
  for (const [name, fraction] of [["left", 0.01], ["right", 0.99]]) {
    await hover(fraction);
    await shown();
    const s = await thumb(page);
    check(s.box[0] >= s.skin[0] && s.box[2] <= s.skin[2] && s.box[1] >= s.skin[1], `the box stays inside the player at the ${name} end`, s);
  }

  // A phone-sized player.
  await page.setViewportSize({ width: 390, height: 844 });
  await page.waitForTimeout(400);
  await hover(0.03);
  await shown();
  const left = await thumb(page);
  check(left.box[0] >= left.skin[0] && left.box[1] >= left.skin[1], "on a phone-sized player the box stays inside, left", left);
  await hover(0.97);
  await shown();
  const right = await thumb(page);
  check(right.box[2] <= right.skin[2] && right.box[1] >= right.skin[1], "on a phone-sized player the box stays inside, right", right);
  await page.waitForTimeout(350);
  await page.screenshot({ path: "/shots/seek-phone.png" });
  const sideways = await page.evaluate(
    () => document.documentElement.scrollWidth > document.documentElement.clientWidth,
  );
  check(!sideways, "the phone-sized page does not scroll sideways");
  await page.setViewportSize({ width: 1280, height: 900 });

  // Full screen: the box is part of the skin, so it is still there.
  await page.evaluate(() => document.querySelector(".video-skin").requestFullscreen().catch(() => {}));
  await page.waitForTimeout(500);
  const full = await page.evaluate(() => document.fullscreenElement !== null);
  if (full) {
    await hover(0.4);
    await shown();
    const m = await markerTime(page);
    check(m !== null, "in full screen the picture shows", m);
    await page.waitForTimeout(350);
    await page.screenshot({ path: "/shots/seek-fullscreen.png" });
    await page.evaluate(() => document.exitFullscreen());
  } else {
    console.log("skip full screen: this browser would not enter it");
  }

  // A second browser that draws with WebGL (on the CPU here), as one with a graphics card does:
  // there "seeked" can come before the frame can be drawn, and the first picture came out black.
  const gl = await chromium.launch({ channel: CHANNEL, args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"] });
  const glCtx = await gl.newContext({ baseURL: BASE, viewport: { width: 1280, height: 900 } });
  await glCtx.request.post("/api/v1/auth/login", {
    data: { username: "admin", password: "demo-password-123" },
    headers: { Origin: BASE },
  });
  const glPage = await glCtx.newPage();
  glPage.on("pageerror", (e) => problems.push(e.message));
  await glPage.goto(`/watch/${id}`);
  const over = glPage.getByRole("button", { name: "Start over" });
  await Promise.race([
    over.click({ timeout: 15000 }).catch(() => {}),
    glPage.waitForFunction(() => document.querySelector("video[aria-label]")?.currentTime > 0.5, null, { timeout: 15000 }).catch(() => {}),
  ]);
  await glPage.waitForFunction(
    () => {
      const e = document.querySelector("video[aria-label]");
      return e && e.currentTime > 0.8 && !e.paused;
    },
    null,
    { timeout: 40000 },
  );
  const g = on(glPage);
  const gt = await g.hover(0.35);
  await g.shown();
  const first = await markerTime(glPage);
  check(
    first !== null && Math.abs(first.t - starts[segmentOf(gt)]) < 0.75,
    "the first picture of a browser that draws with WebGL is the film's, not black",
    first,
  );
  // A picture shader over the film: the box is above the canvas. Chromium only: the headless Firefox
  // of the image has no WebGL 2 to shade with.
  if (chromium === playwright.chromium) {
    await g.bar();
    const star = glPage.getByRole("button", { name: "Picture shader" });
    const sb = await star.boundingBox();
    await glPage.mouse.move(sb.x + sb.width / 2, sb.y + sb.height / 2);
    await star.click();
    await glPage.getByRole("menuitemradio", { name: "Sharpen", exact: true }).click();
    await glPage.waitForFunction(() => document.querySelector("video[data-shaded]") !== null, null, { timeout: 20000 });
    await g.hover(0.7);
    await g.shown();
    const top = await glPage.evaluate(() => {
      const r = document.querySelector(".media-slider-thumbnail").getBoundingClientRect();
      const el = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
      return el?.tagName !== "CANVAS";
    });
    check(top, "with a shader on, the picture is above the shader's canvas");
    await glPage.waitForTimeout(350);
    await glPage.screenshot({ path: "/shots/seek-shader.png" });
  }
  await gl.close();

  const viol = await page.evaluate(() => window.__viol);
  check(viol.length === 0, "no Content Security Policy violation", viol);
  check(problems.length === 0, "no page errors", problems);
  console.log("previews asked for:", JSON.stringify(previews));
  await browser.close();
  console.log(fails.length ? `FAILED: ${fails.length}` : "all checks passed");
  process.exit(fails.length ? 1 : 0);
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
