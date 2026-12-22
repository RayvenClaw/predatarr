// Subtitles while streaming, in a real Chromium (docs/specs/streaming.md §10). Needs the demo started
// with DEMO_FILM=<subs_film.mkv>. The default track must show without touching anything, at the right
// time, after a seek too, and asking for it must not read the rest of the film. Exit code 1 on a failure.
const { chromium } = require("@playwright/test");
const BASE = process.env.BASE || "http://127.0.0.1:18797";
const FILM = /Play Demo.Film.2020.1080p.WEB.AV1-LONG/;
const fails = [];
const check = (ok, what, extra) => { console.log(ok ? "ok  " : "FAIL", what, extra === undefined ? "" : JSON.stringify(extra)); if (!ok) fails.push(what); };

const shown = (page) => page.evaluate(() => {
  const v = document.querySelector("video");
  return {
    t: v.currentTime,
    tracks: [...v.textTracks].filter((t) => t.kind !== "metadata").map((t) => ({ label: t.label, mode: t.mode, cues: t.cues ? t.cues.length : 0 })),
    active: [...v.textTracks].flatMap((t) => [...(t.activeCues || [])].map((c) => ({ text: c.text, start: c.startTime, end: c.endTime }))),
  };
});
const showing = (page, text) => page.waitForFunction((want) => [...document.querySelector("video").textTracks].some((t) => [...(t.activeCues || [])].some((c) => c.text.includes(want))), text, { timeout: 30000 });

(async () => {
  const browser = await chromium.launch({ args: ["--autoplay-policy=no-user-gesture-required"] });
  const ctx = await browser.newContext({ baseURL: BASE, viewport: { width: 1280, height: 800 } });
  const page = await ctx.newPage();
  const vtts = [], problems = [];
  let id = "";
  page.on("response", (r) => {
    if (/subs\/.*\.vtt/.test(r.url())) vtts.push({ url: r.url().split("/subs/")[1], status: r.status() });
    const m = r.url().match(/\/stream\/([0-9a-f]+)\/master/);
    if (m) id = m[1];
  });
  page.on("pageerror", (e) => problems.push(e.message));
  await page.addInitScript(() => { window.__viol = []; document.addEventListener("securitypolicyviolation", (e) => window.__viol.push(e.violatedDirective)); });
  await ctx.request.post("/api/v1/auth/login", { data: { username: "admin", password: "demo-password-123" }, headers: { Origin: BASE } });
  await page.goto("/indexers/search");
  await page.getByPlaceholder("Search your indexers").fill("Demo Film");
  await page.getByRole("button", { name: "Search" }).first().click();
  await page.getByRole("button", { name: FILM }).click();
  await page.waitForURL(/\/watch\//, { timeout: 20000 });
  await page.waitForFunction(() => { const e = document.querySelector("video"); return e && e.currentTime > 0.5 && !e.paused; }, null, { timeout: 60000 });

  const master = await (await ctx.request.get(`/api/v1/stream/${id}/master.m3u8`)).text();
  const media = master.split("\n").filter((l) => l.includes("TYPE=SUBTITLES"));
  check(media.length === 3, "three subtitle tracks are offered", media.length);
  check(media.filter((l) => l.includes("DEFAULT=YES")).length === 1, "exactly one is the default", media);
  check(new Set(media.map((l) => l.match(/NAME="([^"]*)"/)[1])).size === 3, "no name twice", media.map((l) => l.match(/NAME="([^"]*)"/)[1]));

  await showing(page, "English 5");
  let s = await shown(page);
  const cue = s.active[0];
  // Chromium itself may also set a track of the same language to showing; it stays empty.
  check(s.tracks.filter((t) => t.mode === "showing" && t.cues > 0).length === 1 && s.tracks[0].mode === "showing", "the default track shows without touching anything", s.tracks);
  check(Math.abs(cue.start - 5) < 0.05 && Math.abs(cue.end - 8) < 0.05, "the cue sits at its time in the film", cue);
  check(s.t >= cue.start && s.t < cue.end, "the player is inside the cue", { t: s.t });
  check(cue.text === "English 5", "the styling of the file is gone from the text", cue.text);
  await page.locator("video[playsinline]").screenshot({ path: "/shots/subs-1.png" });
  await page.screenshot({ path: "/shots/subs-page.png" });

  const before = (await (await ctx.request.get(`/api/v1/stream/${id}`)).json()).progress;
  check(before.bytes_read < 2 * before.nzb.encoded_bytes, "subtitles did not read the film a second time", { read: before.bytes_read, film: before.nzb.encoded_bytes });
  await page.evaluate(() => { document.querySelector("video").currentTime = 84; });
  await showing(page, "English 85");
  s = await shown(page);
  check(Math.abs(s.active[0].start - 85) < 0.05, "after a seek the cue there shows at its time", s.active[0]);
  await page.screenshot({ path: "/shots/subs-2.png" });

  // The other language, chosen through the player's own API, comes from the compressed track.
  await page.evaluate(() => { const v = document.querySelector("video"); for (const t of v.textTracks) if (t.kind !== "metadata") t.mode = t.label === "Deutsch" ? "showing" : "disabled"; });
  await showing(page, "Deutsch");
  s = await shown(page);
  check(/^(<i>)?Deutsch \d+(<\/i>)?$/.test(s.active[0].text), "the zlib-compressed ASS track shows, its drawings do not", s.active);

  check(vtts.length > 0 && vtts.every((v) => v.status === 200), "every subtitle document was answered", vtts.filter((v) => v.status !== 200));
  check(vtts.length < 80, "only documents near the playhead were asked for", vtts.length);
  check((await page.evaluate(() => window.__viol)).length === 0, "no Content Security Policy violation");
  check(problems.length === 0, "no page errors", problems.slice(0, 4));
  await browser.close();
  console.log(fails.length ? `FAILED: ${fails.length}` : "all ok");
  process.exit(fails.length ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(2); });
