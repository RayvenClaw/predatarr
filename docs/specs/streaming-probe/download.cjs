// Downloading a stream's video in a real Chromium (docs/specs/streaming.md §20): the browser must save
// the file under the release's title while the film goes on playing, and the file must be the posted
// one, not the fMP4 the player gets. Exit code 1 when a check fails.
const { chromium } = require("@playwright/test");
const { createHash } = require("node:crypto");
const { readFileSync } = require("node:fs");
const BASE = process.env.BASE || "http://127.0.0.1:18797";
const DUAL = /Play Demo.Film.2020.1080p.WEB.AV1-DUAL/;
const fails = [];
const check = (ok, what, extra) => {
  console.log(ok ? "ok  " : "FAIL", what, extra === undefined ? "" : JSON.stringify(extra));
  if (!ok) fails.push(what);
};

(async () => {
  const browser = await chromium.launch();
  const ctx = await browser.newContext({
    baseURL: BASE,
    acceptDownloads: true,
    viewport: { width: 1280, height: 900 },
  });
  const page = await ctx.newPage();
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
  await page.getByPlaceholder("Title, release name, anything…").fill("Demo Film");
  await page.getByRole("button", { name: "Search" }).first().click();
  await page.getByRole("button", { name: DUAL }).waitFor({ timeout: 20000 });
  await page.getByRole("button", { name: DUAL }).click();
  await page.waitForURL(/\/watch\//, { timeout: 20000 });
  const link = page.getByRole("link", { name: "Download video" });
  await link.waitFor({ timeout: 40000 });
  const id = page.url().match(/watch\/(\w+)/)[1];

  const [download] = await Promise.all([page.waitForEvent("download"), link.click()]);
  check(/^Demo\.Film\.2020\.1080p\.WEB\.AV1-DUAL\.\w+$/.test(download.suggestedFilename()), "the title names the file", download.suggestedFilename());
  check((await download.failure()) === null, "the browser finished the download");
  const saved = readFileSync(await download.path());
  check(page.url().includes("/watch/"), "the page stayed where it was");
  await page.waitForFunction(() => document.querySelector("video")?.currentTime > 0.3, null, { timeout: 40000 });
  check(true, "the film plays after the click");

  const direct = await ctx.request.get(`/api/v1/stream/${id}/download`);
  const body = await direct.body();
  const hash = (b) => createHash("sha256").update(b).digest("hex");
  check(hash(saved) === hash(body) && saved.length > 0, "the saved file is what the route sends", saved.length);
  check(saved.subarray(0, 4).toString("hex") === "1a45dfa3", "it is the Matroska file, not fMP4");
  check((await page.evaluate(() => window.__viol)).length === 0, "no Content Security Policy violation");
  await browser.close();
  if (fails.length) process.exit(1);
  console.log("all checks passed");
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
