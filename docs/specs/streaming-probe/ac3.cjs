// AC-3 sound in a browser without an AC-3 decoder (docs/specs/streaming.md §21): a real Chromium
// plays an AV1 + 5.1 AC-3 film from the search page, the 440 Hz tone is measured after the decoder,
// and it is still there after a seek. FILM=EAC3 plays the Dolby Digital Plus film instead (§34; start
// the demo with DEMO_EAC3=1), FILM=DTS the DTS film (§26; DEMO_DTS=1). Exit code 1 when a check fails.
const { chromium } = require("@playwright/test");
const BASE = process.env.BASE || "http://127.0.0.1:18797";
const EAC3 = process.env.FILM === "EAC3";
const DTS = process.env.FILM === "DTS";
const CODEC = DTS ? "dtsc" : EAC3 ? "ec-3" : "ac-3";
const NAME = DTS ? "DTS" : EAC3 ? "EAC3" : "AC3";
const RELEASE = "Demo.Film.2020.1080p.WEB.AV1-" + NAME;
const fails = [];
const check = (ok, what, extra) => { console.log(ok ? "ok  " : "FAIL", what, extra === undefined ? "" : JSON.stringify(extra)); if (!ok) fails.push(what); };

// The strongest bin of the sound now playing, and where it lies.
const listen = () => { const a = window.__analyser; const b = new Float32Array(a.frequencyBinCount); a.getFloatFrequencyData(b); let at = 0; b.forEach((v, i) => { if (v > b[at]) at = i; }); return { hz: Math.round(at * a.context.sampleRate / a.fftSize), db: Math.round(b[at]) }; };

(async () => {
  const browser = await chromium.launch({ args: ["--autoplay-policy=no-user-gesture-required"] });
  const ctx = await browser.newContext({ baseURL: BASE, viewport: { width: 1280, height: 800 } });
  const page = await ctx.newPage();
  const problems = [];
  const urls = [];
  page.on("request", (r) => urls.push(r.url()));
  page.on("pageerror", (e) => problems.push("pageerror: " + e.message));
  page.on("console", (m) => { if (m.type() === "error") problems.push("console: " + m.text().slice(0, 200)); });
  await page.addInitScript(() => { window.__viol = []; document.addEventListener("securitypolicyviolation", (e) => window.__viol.push(e.violatedDirective + " " + e.blockedURI)); });
  await ctx.request.post("/api/v1/auth/login", { data: { username: "admin", password: "demo-password-123" }, headers: { Origin: BASE } });
  await page.goto("/indexers/search");
  check(await page.evaluate((c) => !MediaSource.isTypeSupported(`audio/mp4; codecs="${c}"`), CODEC), `this browser has no ${CODEC} decoder`);
  await page.locator('input[name="q"]').fill("Demo Film");
  await page.getByRole("button", { name: "Search" }).first().click();
  await page.getByRole("button", { name: new RegExp("Play " + RELEASE) }).click();
  await page.waitForURL(/\/watch\//, { timeout: 20000 });
  await page.waitForFunction(() => { const e = document.querySelector("video"); return e && e.currentTime > 0.3; }, null, { timeout: 40000 });
  await page.evaluate(() => {
    const c = new AudioContext();
    const a = c.createAnalyser();
    a.fftSize = 8192;
    c.createMediaElementSource(document.querySelector("video")).connect(a);
    a.connect(c.destination);
    window.__analyser = a;
    return c.resume();
  });
  await page.waitForFunction(() => document.querySelector("video").webkitAudioDecodedByteCount > 0, null, { timeout: 20000 });
  check(urls.some((u) => /master\.m3u8\?audio=1/.test(u)), "the player asked for the converted track", urls.filter((u) => /master/.test(u)));
  check(!/No sound/.test(await page.locator("main").innerText()), "the page no longer says there is no sound");
  await page.waitForTimeout(1000);
  const sound = await page.evaluate(listen);
  check(Math.abs(sound.hz - 440) < 12 && sound.db > -60, "the film's 440 Hz tone comes out of the decoder", sound);
  await page.getByRole("button", { name: "Audio track" }).click({ force: true }).catch(() => undefined);
  const menu = await page.getByRole("menuitemradio").allInnerTexts().catch(() => []);
  check(menu.length <= 1 && menu.every((t) => /Converted on the server/.test(t)), "one entry for one sound", menu);
  await page.keyboard.press("Escape");
  await page.screenshot({ path: "/shots/" + NAME.toLowerCase() + "-playing.png" });
  await page.evaluate(() => { const e = document.querySelector("video"); e.currentTime = 4.2; return e.play(); });
  await page.waitForFunction(() => { const e = document.querySelector("video"); return e.currentTime > 4.5 && !e.seeking; }, null, { timeout: 40000 });
  await page.waitForTimeout(500);
  const after = await page.evaluate(listen);
  check(Math.abs(after.hz - 440) < 12 && after.db > -60, "the tone is there after a seek into the next segment", after);
  check((await page.evaluate(() => window.__viol)).length === 0, "no Content Security Policy violation");
  check(problems.length === 0, "no console errors", problems.slice(0, 4));
  await browser.close();
  process.exit(fails.length ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(1); });
