// The Video.js player in a real Chromium (docs/specs/streaming.md §12.3): the audio menu, what an
// audio switch keeps (position, paused/playing, speed, caption track), the Content Security
// Policy, and a phone-sized touch session. Exit code 1 when a check fails.
const { chromium } = require("@playwright/test");
const BASE = process.env.BASE || "http://127.0.0.1:18797";
const DUAL = /Play Demo.Film.2020.1080p.WEB.AV1-DUAL/;
const fails = [];
const check = (ok, what, extra) => { console.log(ok ? "ok  " : "FAIL", what, extra === undefined ? "" : JSON.stringify(extra)); if (!ok) fails.push(what); };

async function start(ctx, page, who) {
  await ctx.request.post("/api/v1/auth/login", { data: { username: "admin", password: "demo-password-123" }, headers: { Origin: BASE } });
  await page.goto("/indexers/search");
  await page.getByPlaceholder("Search your indexers").fill("Demo Film");
  await page.getByRole("button", { name: "Search" }).first().click();
  await page.getByRole("button", { name: DUAL }).waitFor({ timeout: 20000 });
  // The heavy player chunk is not fetched (nor prefetched) by the pages before the watch page.
  check(!page.__reqs.some((u) => /assets\/Player-/.test(u)), "pages before the watch page do not download the player chunk", page.__reqs.filter((u) => /Player-/.test(u)));
  await page.getByRole("button", { name: DUAL }).click();
  await page.waitForURL(/\/watch\//, { timeout: 20000 });
  await page.waitForFunction(() => { const e = document.querySelector("video"); return e && e.currentTime > 0.8 && !e.paused; }, null, { timeout: 40000 });
  check(page.__reqs.some((u) => /assets\/Player-.*\.js/.test(u)), "the watch page loads the player chunk on demand");
}
const state = (page) => page.evaluate(() => { const e = document.querySelector("video"); return { t: +e.currentTime.toFixed(2), paused: e.paused, rate: e.playbackRate, ended: e.ended, src: performance.getEntriesByType("resource").map((r) => r.name).filter((n) => n.includes("master.m3u8")).slice(-1)[0] || "", subs: [...e.textTracks].map((t) => t.mode) }; });
const wake = (page) => page.mouse.move(500 + Math.random() * 50, 350);
const hooks = (page, problems) => {
  page.__reqs = [];
  page.on("request", (r) => page.__reqs.push(r.url()));
  page.on("pageerror", (e) => problems.push("pageerror: " + e.message));
  page.on("console", (m) => { if (m.type() === "error") problems.push("console: " + m.text().slice(0, 200)); });
  page.addInitScript(() => { window.__viol = []; document.addEventListener("securitypolicyviolation", (e) => window.__viol.push(e.violatedDirective + " " + e.blockedURI)); });
};

/** A film whose video is XviD: converted to H.264 on the server, so the browser plays it. */
async function xvid(browser) {
  const problems = [];
  const ctx = await browser.newContext({ baseURL: BASE, viewport: { width: 1280, height: 800 } });
  const page = await ctx.newPage();
  hooks(page, problems);
  await ctx.request.post("/api/v1/auth/login", { data: { username: "admin", password: "demo-password-123" }, headers: { Origin: BASE } });
  await page.goto("/indexers/search");
  await page.getByPlaceholder("Search your indexers").fill("Demo Film");
  await page.getByRole("button", { name: "Search" }).first().click();
  await page.getByRole("button", { name: /Play Demo.Film.2020.DVDRip.XviD-MP3/ }).click();
  await page.waitForURL(/\/watch\//, { timeout: 20000 });
  await page.waitForFunction(() => { const e = document.querySelector("video"); return e && e.currentTime > 1.2 && !e.paused; }, null, { timeout: 60000 });
  const v = await page.evaluate(() => { const e = document.querySelector("video"); const c = document.createElement("canvas"); c.width = 64; c.height = 36; const g = c.getContext("2d"); g.drawImage(e, 0, 0, 64, 36); const d = g.getImageData(0, 0, 64, 36).data; let s = 0, s2 = 0; for (let i = 0; i < d.length; i += 4) { const y = d[i] * 0.3 + d[i + 1] * 0.59 + d[i + 2] * 0.11; s += y; s2 += y * y; } const n = d.length / 4; return { w: e.videoWidth, h: e.videoHeight, t: e.currentTime, mean: s / n, sd: Math.sqrt(Math.max(0, s2 / n - (s / n) ** 2)), dur: e.duration }; });
  check(v.w === 320 && v.h === 180, "the converted XviD film plays at its own size", v);
  check(v.sd > 25, "the picture is the film, not a flat colour (standard deviation of the luma)", v.sd);
  check(/converted for your browser on the server/.test(await page.locator("main").innerText()), "the page says it is converted");
  await page.screenshot({ path: "/shots/x1-xvid.png" });
  await page.evaluate(() => { document.querySelector("video").currentTime = 4.6; });
  await page.waitForFunction(() => { const e = document.querySelector("video"); return e.currentTime > 4.9 && !e.seeking; }, null, { timeout: 40000 });
  check(true, "it seeks into the second segment and keeps playing");
  check((await page.evaluate(() => window.__viol)).length === 0, "xvid: no Content Security Policy violation");
  check(problems.length === 0, "xvid: no console errors", problems.slice(0, 4));
  await page.goto("/indexers/search");
  await page.waitForTimeout(2500);
  await ctx.close();
}

async function desktop(browser) {
  const problems = [];
  const ctx = await browser.newContext({ baseURL: BASE, viewport: { width: 1280, height: 800 } });
  const page = await ctx.newPage();
  hooks(page, problems);
  await start(ctx, page);
  await wake(page);
  const s0 = await state(page);
  check(s0.src.includes("master.m3u8?audio=0"), "starts on the first playable audio playlist", s0.src.slice(-30));

  // Speed 1.5x and the English caption track through the skin's settings menu.
  await page.getByRole("button", { name: "Settings" }).click();
  await page.getByRole("menuitem", { name: /Speed/ }).click();
  await page.getByRole("menuitemradio", { name: /1\.5/ }).click();
  await page.waitForTimeout(300);
  check((await state(page)).rate === 1.5, "the skin's speed menu sets 1.5x");
  await wake(page);
  const cc = page.getByRole("button", { name: /captions/i }).first();
  await cc.click();
  await page.waitForTimeout(500);
  const withCaptions = await state(page);
  check(withCaptions.subs.includes("showing"), "captions can be turned on", withCaptions.subs);
  await page.screenshot({ path: "/shots/p1-captions.png" });
  await wake(page);
  const blurred = await page.evaluate(() => [...document.querySelectorAll(".media-skin, .media-skin *")].filter((e) => !["", "none"].includes(getComputedStyle(e).backdropFilter)).map((e) => String(e.className).slice(0, 60)));
  check(blurred.length === 0, "nothing in the player blurs the film behind it", blurred);
  const bar = await page.evaluate(() => getComputedStyle(document.querySelector(".video-controls")).backgroundColor);
  check(/\/ 0\.65\)|, 0\.65\)/.test(bar), "the control bar is a flat dark tint", bar);

  // The audio menu: two tracks, switch to the other one while playing.
  await wake(page);
  await page.getByRole("button", { name: "Audio track" }).click();
  const items = page.getByRole("menuitemradio");
  const names = await items.allTextContents();
  check(names.length === 2, "the audio menu lists both tracks", names);
  await page.screenshot({ path: "/shots/p2-audio-menu.png" });
  const before = await state(page);
  const other = await items.evaluateAll((els) => els.findIndex((e) => e.getAttribute("aria-checked") !== "true"));
  await items.nth(other).click();
  await page.waitForFunction(() => performance.getEntriesByType("resource").some((r) => r.name.includes("audio=")), null, { timeout: 20000 });
  await page.waitForFunction((t) => { const e = document.querySelector("video"); return e.readyState >= 3 && e.currentTime >= t - 0.7 && !e.paused; }, before.t, { timeout: 30000 });
  await page.waitForTimeout(800);
  const after = await state(page);
  check(after.src.includes("audio="), "the other playlist was loaded", after.src.slice(-30));
  // hls.js empties every text track when it loads a playlist: the seek pictures' cues are written again.
  const thumbs = await page.evaluate(() => {
    const t = Array.from(document.querySelector("video").textTracks).find((t) => t.label === "thumbnails");
    return t?.cues?.length ?? null;
  });
  check(thumbs > 0, "the seek pictures' cues are there after the switch", thumbs);
  check(after.t >= before.t - 0.7 && after.t <= before.t + 4, "it continues at the same place", { before: before.t, after: after.t });
  check(!after.paused || after.ended, "it keeps playing");
  check(after.rate === 1.5, "the speed is kept", after.rate);
  check(after.subs.includes("showing"), "the caption track is kept", after.subs);
  await page.screenshot({ path: "/shots/p3-after-switch.png" });

  // Paused stays paused across a switch.
  // The films are only a few seconds long: pause well before the end, which a slow run could reach.
  await page.evaluate(() => { const v = document.querySelector("video"); v.currentTime = 2; v.pause(); });
  await page.waitForFunction(() => { const v = document.querySelector("video"); return !v.seeking && v.currentTime >= 1.9; }, null, { timeout: 20000 });
  await wake(page);
  await page.getByRole("button", { name: "Audio track" }).click();
  const items2 = page.getByRole("menuitemradio");
  const other2 = await items2.evaluateAll((els) => els.findIndex((e) => e.getAttribute("aria-checked") !== "true"));
  const pausedAt = (await state(page)).t;
  await items2.nth(other2).click();
  await page.waitForFunction(() => { const e = document.querySelector("video"); return e.readyState >= 2; }, null, { timeout: 30000 });
  await page.waitForTimeout(2500);
  const stay = await state(page);
  check(stay.paused, "a paused video stays paused after a switch", stay);
  check(Math.abs(stay.t - pausedAt) < 1, "and at the same place", { pausedAt, now: stay.t });

  const viol = await page.evaluate(() => window.__viol);
  check(viol.length === 0, "no Content Security Policy violation", viol);
  check(problems.length === 0, "no console errors or page errors", problems.slice(0, 5));

  // Leaving stops the stream.
  const id = page.url().split("/watch/")[1].split(/[?#]/)[0];
  await page.goto("/indexers/search");
  await page.waitForTimeout(3000);
  check((await ctx.request.get(`/api/v1/stream/${id}`)).status() === 404, "leaving the page stops the stream");
  await ctx.close();
}

async function phone(browser) {
  const problems = [];
  const ctx = await browser.newContext({ baseURL: BASE, viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, deviceScaleFactor: 3 });
  const page = await ctx.newPage();
  hooks(page, problems);
  await start(ctx, page);
  const box = await page.locator("video[playsinline]").boundingBox();
  check(box && box.width <= 390 && box.width > 300, "the video fits the phone's width", box);
  const scroll = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
  check(scroll <= 0, "no sideways scrolling", scroll);
  // A tap wakes the controls (or hides them): tap until the audio button is there.
  for (let i = 0; i < 3 && !(await page.getByRole("button", { name: "Audio track" }).isVisible()); i++) {
    await page.touchscreen.tap(195, box.y + box.height / 2);
    await page.waitForTimeout(600);
  }
  await page.screenshot({ path: "/shots/m1-phone.png" });
  const audio = page.getByRole("button", { name: "Audio track" });
  const ab = await audio.boundingBox();
  check(ab && ab.height >= 44 && ab.width >= 44, "the audio button is a touch-sized target", ab);
  await audio.tap();
  const menu = await page.getByRole("menu", { name: "Audio track" }).boundingBox();
  check(menu && menu.x >= 0 && menu.x + menu.width <= 390, "the audio menu stays on screen", menu);
  const reachable = await page.getByRole("menuitemradio").evaluateAll((els) => els.map((e) => { const r = e.getBoundingClientRect(); const top = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2); return !!top && e.contains(top); }));
  check(reachable.length === 2 && reachable.every(Boolean), "every audio menu item can be touched (nothing covers it)", reachable);
  await page.screenshot({ path: "/shots/m2-phone-menu.png" });
  const viol = await page.evaluate(() => window.__viol);
  check(viol.length === 0, "phone: no Content Security Policy violation", viol);
  check(problems.length === 0, "phone: no console errors", problems.slice(0, 5));
  await ctx.close();
}

(async () => {
  const browser = await chromium.launch({ args: ["--no-sandbox"] });
  try { await desktop(browser); } catch (e) { check(false, "desktop flow finished: " + e.message.split("\n")[0]); }
  await new Promise((r) => setTimeout(r, 1500));
  try { await xvid(browser); } catch (e) { check(false, "xvid flow finished: " + e.message.split("\n")[0]); }
  // One stream per user: let the server drop the first before the phone starts.
  await new Promise((r) => setTimeout(r, 1500));
  try { await phone(browser); } catch (e) { check(false, "phone flow finished: " + e.message.split("\n")[0]); }
  await browser.close();
  console.log(fails.length ? `${fails.length} FAILED: ${fails.join("; ")}` : "all checks passed");
  process.exit(fails.length ? 1 : 0);
})();
