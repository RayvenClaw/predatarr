// The steps and the details of a stream in a real Chromium (docs/specs/streaming.md §19): the real
// player must reach the first picture, the steps must fold away, the file's format must show, and
// no phone-sized layout may scroll sideways. Exit code 1 when a check fails.
const { chromium } = require("@playwright/test");
const BASE = process.env.BASE || "http://127.0.0.1:18797";
const DUAL = /Play Demo.Film.2020.1080p.WEB.AV1-DUAL/;
const fails = [];
const check = (ok, what, extra) => {
  console.log(ok ? "ok  " : "FAIL", what, extra === undefined ? "" : JSON.stringify(extra));
  if (!ok) fails.push(what);
};

(async () => {
  const browser = await chromium.launch();
  const ctx = await browser.newContext({ baseURL: BASE, viewport: { width: 1280, height: 900 } });
  const page = await ctx.newPage();
  const problems = [];
  page.on("pageerror", (e) => problems.push(e.message));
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

  // The list is up from the start and stays until the film can play.
  const list = page.getByRole("list", { name: "Getting the stream ready" });
  await list.waitFor({ timeout: 20000 });
  check((await list.getByRole("listitem").count()) === 7, "the list has all seven steps");
  await page.screenshot({ path: "/shots/steps-preparing.png", fullPage: true });

  await page.waitForFunction(
    () => {
      const e = document.querySelector("video");
      return e && e.currentTime > 0.8 && !e.paused;
    },
    null,
    { timeout: 40000 },
  );
  const folded = page.locator("details", { hasText: "How the stream started" });
  await folded.waitFor({ state: "attached", timeout: 10000 });
  check(!(await folded.evaluate((d) => d.open)), "the steps fold away once the film can play");
  await folded.locator("summary").click();
  const states = await folded
    .locator("li")
    .evaluateAll((l) => l.map((e) => e.getAttribute("data-state")));
  check(states.every((s) => s === "done"), "every step reads done", states);
  const text = await folded.innerText();
  check(/Matroska/.test(text), "the probing step names the container");
  check(/Built in/.test(text), "the first segment says how long it took");
  check(/\d+(\.\d+)? (ms|s)/.test(text), "the server's steps show their time");

  const facts = await page.locator("details", { hasText: "About this stream" }).innerText();
  for (const want of ["Format", "Matroska", "Posted as", "AV1", "Audio", "FLAC", "Opus", "Subtitles"]) {
    check(facts.includes(want), `the details show ${want}`);
  }
  check(/[1-9]\d* built so far/.test(facts), "the details count the segments", facts.match(/\d+ built so far/));
  await page.screenshot({ path: "/shots/steps-playing.png", fullPage: true });

  await page.setViewportSize({ width: 390, height: 844 });
  await page.waitForTimeout(300);
  const sideways = await page.evaluate(
    () => document.documentElement.scrollWidth > document.documentElement.clientWidth,
  );
  check(!sideways, "a phone-sized page does not scroll sideways");
  await page.screenshot({ path: "/shots/steps-phone.png", fullPage: true });

  const viol = await page.evaluate(() => window.__viol);
  check(viol.length === 0, "no Content Security Policy violation", viol);
  check(problems.length === 0, "no page errors", problems);
  await browser.close();
  console.log(fails.length ? `FAILED: ${fails.length}` : "all checks passed");
  process.exit(fails.length ? 1 : 0);
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
