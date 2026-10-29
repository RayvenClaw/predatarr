// Drives the real GUI in Chromium: log in, search, press Play on the AV1/FLAC release, watch it play,
// seek, switch nothing else; then open the H.264 release, which Chromium cannot decode.
const { chromium } = require("@playwright/test");
const BASE = process.env.BASE || "http://127.0.0.1:18797";
const shots = (n) => `/shots/${n}.png`;

async function main() {
  const browser = await chromium.launch({ args: ["--no-sandbox"] });
  const ctx = await browser.newContext({ baseURL: BASE, viewport: { width: 1280, height: 800 } });
  const page = await ctx.newPage();
  const problems = [];
  page.on("pageerror", (e) => problems.push("pageerror: " + e.message));
  page.on("console", (m) => { if (m.type() === "error") problems.push("console: " + m.text()); });
  page.on("requestfailed", (r) => problems.push("requestfailed: " + r.url().slice(-60) + " " + (r.failure() || {}).errorText));

  const login = await ctx.request.post("/api/v1/auth/login", { data: { username: "admin", password: "demo-password-123" }, headers: { Origin: BASE } });
  console.log("login", login.status());
  await page.goto("/indexers/search");
  await page.getByPlaceholder("Title, release name, anything…").fill("Demo Film");
  await page.getByRole("button", { name: "Search" }).first().click();
  await page.getByRole("button", { name: /Play Demo.Film.2020.1080p.WEB.AV1-FLAC/ }).waitFor({ timeout: 20000 });
  await page.screenshot({ path: shots("1-search") });

  const support = await page.evaluate(() => ({
    av1: MediaSource.isTypeSupported('video/mp4; codecs="av01.0.00M.08,flac"'),
    h264: MediaSource.isTypeSupported('video/mp4; codecs="avc1.64000c,mp4a.40.2"'),
  }));
  console.log("this Chromium decodes:", JSON.stringify(support));

  await page.getByRole("button", { name: /Play Demo.Film.2020.1080p.WEB.AV1-FLAC/ }).click();
  await page.waitForURL(/\/watch\//, { timeout: 20000 });
  console.log("watch url", page.url().replace(BASE, ""));
  await page.screenshot({ path: shots("2-preparing") }).catch(() => {});

  const v = page.locator("video");
  await v.waitFor({ timeout: 30000 });
  // Playing: time advances, not paused, frames decoded at the stream's size.
  await page.waitForFunction(() => { const e = document.querySelector("video"); return e && e.currentTime > 1.2 && !e.paused; }, null, { timeout: 40000 });
  const first = await page.evaluate(() => { const e = document.querySelector("video"); return { t: e.currentTime, w: e.videoWidth, h: e.videoHeight, dur: e.duration, rs: e.readyState, buffered: Array.from({ length: e.buffered.length }, (_, i) => [e.buffered.start(i), e.buffered.end(i)]) }; });
  console.log("playing:", JSON.stringify(first));
  await page.screenshot({ path: shots("3-playing") });

  // Seek into the second segment and keep playing.
  await page.evaluate(() => { document.querySelector("video").currentTime = 4.6; });
  await page.waitForFunction(() => { const e = document.querySelector("video"); return e.currentTime > 4.9 && !e.seeking; }, null, { timeout: 30000 });
  const seeked = await page.evaluate(() => { const e = document.querySelector("video"); return { t: e.currentTime, ended: e.ended, seeking: e.seeking }; });
  console.log("after seek:", JSON.stringify(seeked));
  await page.waitForFunction(() => document.querySelector("video").ended || document.querySelector("video").currentTime > 5.2, null, { timeout: 30000 });
  console.log("reached the end region:", await page.evaluate(() => document.querySelector("video").currentTime.toFixed(2)));
  await page.screenshot({ path: shots("4-after-seek") });

  // Seek back to the start: the first segment again, from the cache.
  await page.evaluate(() => { const e = document.querySelector("video"); e.currentTime = 0.2; e.play().catch(() => {}); });
  await page.waitForFunction(() => { const e = document.querySelector("video"); return e.currentTime > 0.9 && !e.seeking; }, null, { timeout: 20000 });
  console.log("seek back ok");

  // Leave the page: the stream is stopped.
  const id = page.url().split("/watch/")[1].split(/[?#]/)[0];
  await page.goto("/indexers/search");
  await page.waitForTimeout(3500);
  const gone = await ctx.request.get(`/api/v1/stream/${id}`);
  console.log("stream after leaving:", gone.status());

  // The H.264 release: Chromium has no H.264 decoder, so the page must say so, not show a black player.
  await page.getByPlaceholder("Title, release name, anything…").fill("Demo Film");
  await page.getByRole("button", { name: "Search" }).first().click();
  await page.getByRole("button", { name: /Play Demo.Film.2020.1080p.WEB.H264-AAC/ }).click();
  await page.waitForURL(/\/watch\//, { timeout: 20000 });
  await page.waitForTimeout(4000);
  const text = await page.locator("main, body").first().innerText();
  console.log("H.264 page says:", JSON.stringify(text.replace(/\s+/g, " ").slice(0, 300)));
  await page.screenshot({ path: shots("5-h264") });

  console.log("problems:", JSON.stringify(problems.slice(0, 12)));
  await browser.close();
}
main().catch((e) => { console.error("FAILED", e); process.exit(1); });
