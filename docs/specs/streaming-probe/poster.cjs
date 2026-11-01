// Posters of the NZB Library in a real Chromium (docs/specs/nzb-library.md): a frame of the playing film
// through hls.js and the real Content Security Policy, taken while paused, in full screen and on stopping;
// the list that shows it; an uploaded file; a phone. Exit code 1 when a check fails.
const { chromium } = require("@playwright/test");
const BASE = process.env.BASE || "http://127.0.0.1:18797";
const FILM = /Play Demo.Film.2020.1080p.WEB.AV1-DUAL/;
const fails = [];
const check = (ok, what, extra) => { console.log(ok ? "ok  " : "FAIL", what, extra === undefined ? "" : JSON.stringify(extra)); if (!ok) fails.push(what); };
const playing = (page) => page.waitForFunction(() => { const e = document.querySelector("video"); return e && e.currentTime > 0.8 && !e.paused; }, null, { timeout: 40000 });
const pause = (page) => page.evaluate(() => document.querySelector("video").pause());
const loaded = (img) => img.evaluate((e) => new Promise((done) => { const end = () => done({ w: e.naturalWidth, h: e.naturalHeight, src: e.src.slice(0, 40), shown: [e.clientWidth, e.clientHeight] }); e.complete ? end() : e.addEventListener("load", end, { once: true }); e.addEventListener("error", end, { once: true }); }));

(async () => {
  const browser = await chromium.launch();
  const problems = [];
  const ctx = await browser.newContext({ baseURL: BASE, viewport: { width: 1366, height: 768 } });
  const page = await ctx.newPage();
  page.on("pageerror", (e) => problems.push("pageerror: " + e.message));
  page.on("console", (m) => { if (m.type() === "error" && !/404|ERR_ABORTED/.test(m.text())) problems.push("console: " + m.text().slice(0, 200)); });
  await page.addInitScript(() => { window.__viol = []; document.addEventListener("securitypolicyviolation", (e) => window.__viol.push(e.violatedDirective + " " + e.blockedURI)); });
  await ctx.request.post("/api/v1/auth/login", { data: { username: "admin", password: "demo-password-123" }, headers: { Origin: BASE } });

  // A release not saved yet: stopping does not ask, the paused player offers the frame.
  await page.goto("/indexers/search");
  await page.getByPlaceholder("Title, release name, anything…").fill("Demo Film");
  await page.getByRole("button", { name: "Search" }).first().click();
  await page.getByRole("button", { name: FILM }).click();
  await page.waitForURL(/\/watch\//, { timeout: 20000 });
  await playing(page);
  await pause(page);
  const button = page.getByRole("button", { name: "Use this frame as poster" });
  await button.waitFor({ timeout: 5000 });
  await page.screenshot({ path: "/shots/p1-paused.png" });
  await button.click();
  let dialog = page.getByRole("dialog");
  await dialog.getByText("saved to the library along with it").waitFor({ timeout: 5000 });
  const preview = await loaded(dialog.getByRole("img", { name: "The frame on screen" }));
  check(preview.w > 0 && preview.src.startsWith("data:image/"), "the frame shows in the dialog under the CSP", preview);
  await page.screenshot({ path: "/shots/p2-dialog.png" });
  await dialog.getByRole("button", { name: "Use as poster", exact: true }).click();
  await page.getByText("Has a poster").waitFor({ timeout: 10000 });
  check(await page.evaluate(() => document.querySelector("video").paused), "the film stays paused after the frame was taken");

  const entries = await (await ctx.request.get("/api/v1/nzb-library")).json();
  const saved = entries[0];
  const image = await ctx.request.get(`/api/v1/nzb-library/${saved.id}/poster?v=${saved.poster_version}`);
  const bytes = (await image.body()).length;
  check(entries.length === 1 && image.status() === 200, "saving and the poster went together", { entries: entries.length, type: image.headers()["content-type"] });
  check(/image\/(webp|jpeg)/.test(image.headers()["content-type"]) && bytes < 200 * 1024, "a frame is small enough for a long list", { bytes });
  check(/immutable/.test(image.headers()["cache-control"] || ""), "a browser keeps it for good");

  // Full screen: the dialog has to show above the film.
  await page.evaluate(() => document.querySelector("video").closest("[class*=skin], media-container, div").parentElement.requestFullscreen().catch(() => {}));
  await page.waitForTimeout(300);
  const full = await page.evaluate(() => document.fullscreenElement !== null);
  await button.click();
  await dialog.getByRole("button", { name: "Cancel" }).waitFor({ timeout: 5000 });
  const on = await dialog.getByRole("button", { name: "Use as poster", exact: true }).evaluate((e) => { const r = e.getBoundingClientRect(); const top = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2); return e === top || e.contains(top); });
  check(on, "in full screen the dialog is on top of the film", { full });
  await page.screenshot({ path: "/shots/p3-fullscreen.png" });
  await dialog.getByRole("button", { name: "Cancel" }).click();
  if (full) await page.evaluate(() => document.exitFullscreen());

  // The list.
  await page.getByRole("link", { name: "Stop and go back" }).click();
  await page.waitForURL(/\/indexers\/search/);
  await page.waitForTimeout(1500); // The stream stops a moment after the page is left: one per user.
  await page.goto("/nzb-library");
  const row = page.getByRole("row", { name: /Demo.Film/ });
  const thumb = row.getByRole("button", { name: /^Poster of/ }).locator("img");
  await thumb.waitFor({ timeout: 10000 });
  const shown = await loaded(thumb);
  check(shown.w > 0 && shown.shown[0] === 48 && shown.shown[1] === 72, "the list shows it at a poster's shape", shown);
  await page.screenshot({ path: "/shots/p4-list.png" });
  const sideways = await page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth);
  check(!sideways, "the laptop page does not scroll sideways");
  const clipped = await page.getByRole("table", { name: "Saved NZB files" }).evaluate((t) => t.parentElement.scrollWidth - t.parentElement.clientWidth);
  check(clipped <= 0, "every action of a row is in sight on a laptop", { clipped });

  // A file: a real 2000 x 3000 PNG comes out small.
  await row.getByRole("button", { name: /^Poster of/ }).click();
  dialog = page.getByRole("dialog");
  await loaded(dialog.locator("img"));
  await page.screenshot({ path: "/shots/p5-poster-dialog.png" });
  const png = await page.evaluate(async () => { const c = document.createElement("canvas"); c.width = 2000; c.height = 3000; const g = c.getContext("2d"); const f = g.createLinearGradient(0, 0, 2000, 3000); f.addColorStop(0, "#c0392b"); f.addColorStop(1, "#2980b9"); g.fillStyle = f; g.fillRect(0, 0, 2000, 3000); g.fillStyle = "#fff"; g.font = "300px sans-serif"; g.fillText("POSTER", 200, 1500); const b = await new Promise((d) => c.toBlob(d, "image/png")); return [...new Uint8Array(await b.arrayBuffer())]; });
  await dialog.locator("input[type=file]").setInputFiles({ name: "poster.png", mimeType: "image/png", buffer: Buffer.from(png) });
  await dialog.waitFor({ state: "detached", timeout: 15000 });
  const after = (await (await ctx.request.get("/api/v1/nzb-library")).json())[0];
  const small = await ctx.request.get(`/api/v1/nzb-library/${after.id}/poster?v=${after.poster_version}`);
  check(after.poster_version !== saved.poster_version && (await small.body()).length < 100 * 1024, "a large file is made small", { from: png.length, to: (await small.body()).length });
  await page.waitForFunction((v) => [...document.querySelectorAll("img")].some((i) => i.src.includes(v) && i.naturalWidth === 480 && i.naturalHeight === 720), after.poster_version, { timeout: 10000 });
  check(true, "the row shows the new picture at once, 480 x 720");
  await page.screenshot({ path: "/shots/p6-list-upload.png" });

  // Removed, it can be set again on stopping a stream started here.
  await row.getByRole("button", { name: /^Poster of/ }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Remove poster" }).click();
  await page.getByRole("dialog").waitFor({ state: "detached", timeout: 10000 });
  await row.getByRole("button", { name: /^Watch/ }).click();
  await page.waitForURL(/\/watch\//, { timeout: 20000 });
  await playing(page);
  await page.getByRole("link", { name: "Stop and go back" }).click();
  dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "Keep watching" }).waitFor({ timeout: 5000 });
  check(await page.evaluate(() => document.querySelector("video").paused), "stopping holds the film for the question");
  await dialog.getByRole("button", { name: "Keep watching" }).click();
  await page.waitForFunction(() => !document.querySelector("video").paused || document.querySelector("video").ended, null, { timeout: 5000 });
  check(true, "keep watching goes on");
  await page.evaluate(() => { const v = document.querySelector("video"); v.currentTime = 2; return v.play(); });
  await page.getByRole("link", { name: "Stop and go back" }).click();
  dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "Use as poster and stop" }).click();
  await page.waitForURL(/\/nzb-library/, { timeout: 10000 });
  const stopped = await loaded(page.getByRole("row", { name: /Demo.Film/ }).getByRole("button", { name: /^Poster of/ }).locator("img"));
  check(stopped.w > 0, "the frame taken on stopping is in the list on return", stopped);

  // A phone.
  await page.setViewportSize({ width: 390, height: 844 });
  await page.waitForTimeout(300);
  await page.screenshot({ path: "/shots/p7-phone.png" });
  const phone = await page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth);
  check(!phone, "the phone page does not scroll sideways");

  const viol = await page.evaluate(() => window.__viol);
  check(viol.length === 0, "no CSP violation", viol);
  check(problems.length === 0, "no console error", problems);
  await browser.close();
  console.log(fails.length ? `FAILED: ${fails.length}` : "ALL OK");
  process.exit(fails.length ? 1 : 0);
})().catch((e) => { console.log("FAIL", e.message.slice(0, 600)); process.exit(1); });
