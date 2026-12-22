// How long a viewer waits (docs/specs/streaming.md §45): from the click on Play to the first moving
// picture, and from a seek to the picture there, in Chromium over a link with a delay. The film is the
// one of seek_film.sh (DEMO_FILM); a slow provider comes from the demo's DEMO_LINE. Prints the median
// of ROUNDS starts, the requests of the last one, and the seeks. LATENCY_MS is the browser's link.
// BROWSER=firefox checks that every file is asked for once there too (without the link's delay).
const playwright = require("@playwright/test");
const BROWSER = process.env.BROWSER || "chromium";
const BASE = process.env.BASE || "http://127.0.0.1:18797";
const ROUNDS = Number(process.env.ROUNDS || 5);
const LATENCY = Number(process.env.LATENCY_MS || 40);
const FILM = process.env.FILM || "AV1-LONG";
const median = (v) => [...v].sort((a, b) => a - b)[Math.floor(v.length / 2)];

async function main() {
  const browser = await playwright[BROWSER].launch(BROWSER === "chromium" ? { args: ["--no-sandbox"] } : {});
  const ctx = await browser.newContext({ baseURL: BASE, viewport: { width: 1280, height: 800 }, serviceWorkers: "block" });
  await ctx.request.post("/api/v1/auth/login", { data: { username: "admin", password: "demo-password-123" }, headers: { Origin: BASE } });
  const page = await ctx.newPage();
  // How often each address of a stream was asked for: the player must start once (see below).
  const asked = new Map();
  page.on("request", (r) => {
    if (/\/stream\/[^/]+\/(master|index|init|seg)/.test(r.url())) asked.set(r.url(), (asked.get(r.url()) || 0) + 1);
  });
  if (BROWSER === "chromium") {
    const cdp = await ctx.newCDPSession(page);
    await cdp.send("Network.enable");
    await cdp.send("Network.emulateNetworkConditions", { offline: false, latency: LATENCY, downloadThroughput: 12_500_000, uploadThroughput: 12_500_000 });
  }
  // The first time a <video> moves, on the page's own clock.
  await page.addInitScript(() => {
    window.__moved = null;
    const look = () => {
      const v = document.querySelector("video");
      if (v && !v.dataset.seen) {
        v.dataset.seen = "1";
        const heard = (now, m) => {
          window.__frame = { at: performance.now(), media: m.mediaTime };
          if (window.__moved === null) window.__moved = performance.now();
          v.requestVideoFrameCallback(heard);
        };
        v.requestVideoFrameCallback(heard);
      }
      requestAnimationFrame(look);
    };
    requestAnimationFrame(look);
  });

  const starts = [];
  let trace = [];
  const seeks = [];
  for (let round = 0; round < ROUNDS; round++) {
    await page.goto("/indexers/search");
    await page.getByPlaceholder("Search your indexers").fill("Demo Film");
    await page.getByRole("button", { name: "Search" }).first().click();
    const play = page.getByRole("button", { name: new RegExp(`Play Demo.Film.2020.1080p.WEB.${FILM}`) });
    await play.waitFor({ timeout: 20_000 });
    await page.waitForTimeout(1500);
    const clicked = await play.evaluate((b) => {
      performance.clearResourceTimings();
      window.__moved = null;
      const t = performance.now();
      b.click();
      return t;
    });
    // A place kept from the round before would ask first: start over.
    const over = page.getByRole("button", { name: "Start over" });
    await Promise.race([page.waitForFunction(() => window.__moved !== null, null, { timeout: 60_000 }), over.waitFor({ timeout: 60_000 }).then(() => over.click()).catch(() => {})]);
    await page.waitForFunction(() => window.__moved !== null, null, { timeout: 60_000 });
    starts.push(Math.round((await page.evaluate(() => window.__moved)) - clicked));
    trace = await page.evaluate((t0) => performance.getEntriesByType("resource")
      .filter((e) => /\/api\/v1\/(stream|positions)|Player|hls/.test(e.name))
      .map((e) => `${String(Math.round(e.startTime - t0)).padStart(6)} +${String(Math.round(e.duration)).padStart(5)} ms  ${e.name.replace(/^.*?(\/api\/v1\/stream\/)[^/?]+/, "$1ID").replace(/^https?:\/\/[^/]+/, "").slice(0, 80)}`), clicked);
    if (round === ROUNDS - 1) {
      for (const at of [80, 30, 105, 55, 95]) {
        const ms = await page.evaluate(async (at) => {
          const v = document.querySelector("video");
          const t = performance.now();
          window.__frame = null;
          v.currentTime = at;
          while (!(window.__frame && Math.abs(window.__frame.media - at) < 2)) await new Promise((r) => setTimeout(r, 5));
          return window.__frame.at - t;
        }, at);
        seeks.push(Math.round(ms));
        await page.waitForTimeout(700);
      }
    }
    const id = page.url().split("/watch/")[1].split(/[?#]/)[0];
    // Gone for good, so the next round is a start and not a return to this stream.
    const gone = await ctx.request.delete(`/api/v1/stream/${id}`, { headers: { Origin: BASE, "Content-Type": "application/json" } });
    if (gone.status() !== 204) throw new Error(`the stream was not stopped: ${gone.status()}`);
  }
  console.log(JSON.stringify({ click_to_picture_ms: median(starts), starts, seek_to_picture_ms: median(seeks), seeks }));
  console.log(trace.join("\n"));
  // A player that is mounted more than once loads its playlist again each time; a preload the player
  // does not take up is loaded twice.
  const again = [...asked].filter(([url, n]) => n > 1 && !/\/seg\/[1-9]/.test(url)).map(([url, n]) => `${n}x ${url.split("/stream/")[1]}`);
  console.log(again.length ? `FAILED: asked for more than once: ${again.slice(0, 6).join(", ")}` : "every playlist, init and first segment was asked for once");
  if (again.length) process.exitCode = 1;
  await browser.close();
}
main().catch((e) => { console.error("FAILED", e); process.exit(1); });
