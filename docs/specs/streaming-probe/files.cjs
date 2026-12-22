// The files of a release (docs/specs/streaming.md §22) in a real Chromium: a release of a book, two
// pictures and files nobody opens is listed instead of failing; a picture opens and steps to the next;
// the book is read chapter by chapter as plain text (its script does nothing); a release of two films
// plays one, goes back to the list and plays the other. Exit code 1 when a check fails.
const { chromium } = require("@playwright/test");
const BASE = process.env.BASE || "http://127.0.0.1:18797";
const fails = [];
const check = (ok, what, extra) => { console.log(ok ? "ok  " : "FAIL", what, extra === undefined ? "" : JSON.stringify(extra)); if (!ok) fails.push(what); };

(async () => {
  const browser = await chromium.launch({ args: ["--autoplay-policy=no-user-gesture-required"] });
  const ctx = await browser.newContext({ baseURL: BASE, viewport: { width: 1280, height: 900 } });
  const page = await ctx.newPage();
  const problems = [];
  page.on("pageerror", (e) => problems.push("pageerror: " + e.message));
  page.on("console", (m) => { if (m.type() === "error") problems.push("console: " + m.text().slice(0, 200)); });
  await page.addInitScript(() => { window.__viol = []; document.addEventListener("securitypolicyviolation", (e) => window.__viol.push(e.violatedDirective + " " + e.blockedURI)); });
  await ctx.request.post("/api/v1/auth/login", { data: { username: "admin", password: "demo-password-123" }, headers: { Origin: BASE } });

  const start = async (title) => {
    await page.goto("/indexers/search");
    await page.getByPlaceholder("Search your indexers").fill("Demo");
    await page.getByRole("button", { name: "Search" }).first().click();
    await page.getByRole("button", { name: new RegExp("Play " + title.replace(/\./g, "\\.")) }).click();
    await page.waitForURL(/\/watch\//, { timeout: 20000 });
  };

  // ---- a shelf: a book, pictures, files nobody opens ----
  await start("Demo.Shelf.2020.Books.Pictures");
  await page.getByText("Files in this release").waitFor({ timeout: 40000 });
  check(true, "a release without video shows its files instead of failing");
  check(!/cannot be streamed/.test(await page.locator("main").innerText()), "no failure text");
  const rows = await page.locator("li[data-kind]").evaluateAll((l) => l.map((x) => [x.dataset.kind, x.innerText.split("\n")[0], !!x.querySelector("button")]));
  console.log(JSON.stringify(rows));
  const row = (name) => rows.find((r) => r[1].includes(name));
  check(row("The.Demo.Tale.epub")?.[0] === "epub" && row("The.Demo.Tale.epub")[2], "the book has a Read button");
  check(row("The.Pandoc.Tale.epub")?.[0] === "epub", "the book a real tool wrote has one too");
  const formats = ["png", "jpg", "gif", "webp", "bmp", "avif", "svg"];
  for (const f of formats) check(row(`sample.${f}`)?.[0] === "image" && row(`sample.${f}`)[2], `sample.${f} is a picture with a View button`);
  check(row("readme.txt")?.[0] === "other" && !row("readme.txt")[2], "a text is listed and cannot be opened");
  check(row("data.bin")?.[0] === "other" && !row("data.bin")[2], "a binary file is listed and cannot be opened");
  await page.screenshot({ path: "/shots/files-list.png" });

  // Every picture, decoded by the browser (the 96x64 cover, then the formats at 64x48), stepped through.
  const dialog = page.getByRole("dialog");
  await page.getByRole("button", { name: "View cover.png" }).click();
  // The release lists its pictures by name, and the dialog steps through them in that order.
  const order = ["cover.png", ...formats.map((f) => `sample.${f}`)].sort();
  const seen = [];
  for (const name of order) {
    const img = dialog.getByRole("img", { name });
    await img.waitFor();
    const ok = await page.waitForFunction(() => { const i = document.querySelector("dialog img"); return i && i.complete && i.naturalWidth > 0 ? [i.naturalWidth, i.naturalHeight] : null; }, null, { timeout: 15000 }).then((h) => h.jsonValue()).catch(() => null);
    seen.push([name, ok]);
    if (name === "sample.svg") await page.screenshot({ path: "/shots/files-svg.png" });
    if (name !== order[order.length - 1]) await page.keyboard.press("ArrowRight");
  }
  console.log(JSON.stringify(seen));
  check(seen.every(([n, d]) => d && (n === "cover.png" ? d[0] === 96 : d[0] === 64 && d[1] === 48)), "every format is decoded by the browser at its real size", seen);
  check(await page.title() !== "pwned" && !/pwned/.test(await page.title()), "the script in the svg did not run", await page.title());
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "detached" });
  // The address opened by hand: the svg is a download, not a page that runs.
  const stream = new URL(page.url()).pathname.split("/").pop();
  const files = await (await ctx.request.get(`/api/v1/stream/${stream}/files`)).json();
  const svgId = files.entries.find((e) => e.name.endsWith("sample.svg")).id;
  const raw = await ctx.request.get(`/api/v1/stream/${stream}/files/${svgId}/image`);
  check(raw.headers()["content-type"] === "image/svg+xml" && /attachment/.test(raw.headers()["content-disposition"] || ""), "the svg is served as image/svg+xml, as a download", raw.headers());
  const pngId = files.entries.find((e) => e.name.endsWith("sample.png")).id;
  check((await ctx.request.get(`/api/v1/stream/${stream}/files/${pngId}/image`)).headers()["content-disposition"] === undefined, "a png is shown inline");
  const notPicture = files.entries.find((e) => e.name.endsWith("readme.txt")).id;
  check((await ctx.request.get(`/api/v1/stream/${stream}/files/${notPicture}/image`)).status() === 415, "a text is not served as a picture");

  // The book, chapter by chapter.
  await page.getByRole("button", { name: "Read The.Demo.Tale.epub" }).click();
  await page.getByRole("heading", { name: "The Demo Tale" }).waitFor();
  const first = page.getByRole("article", { name: "The beginning" });
  await first.waitFor();
  const text = await first.innerText();
  check(/Once upon a time there was a demo\./.test(text), "the chapter reads as text", text.slice(0, 80));
  check(await first.locator("em").count() === 1 && await first.locator("strong").count() === 1, "its styles survive as emphasis");
  check(/•\s+one/.test(text) && /•\s+two/.test(text), "its list keeps its bullets", text);
  await page.waitForFunction(() => { const i = document.querySelector("article img"); return i && i.complete && i.naturalWidth > 0; }, null, { timeout: 15000 });
  check(true, "the picture of the book loads from the stream");
  check(await page.title() !== "pwned" && !/pwned/.test(await page.title()), "the script in the book did not run", await page.title());
  check(await first.locator("script, style, a, iframe").count() === 0, "no markup of the book reached the page");
  await page.screenshot({ path: "/shots/files-book.png" });
  await page.getByRole("button", { name: "Next" }).click();
  await page.getByRole("article", { name: "The end" }).waitFor();
  check(await page.locator("article blockquote").count() === 1, "the second chapter has its quote");
  await page.getByRole("button", { name: "Back to the files" }).click();
  await page.getByText("Files in this release").waitFor();

  // A book a real tool wrote: every chapter reads, every picture of it (png and svg) is decoded.
  await page.getByRole("button", { name: "Read The.Pandoc.Tale.epub" }).click();
  await page.getByRole("heading", { name: "The Pandoc Tale" }).waitFor();
  const chapters = await page.getByRole("combobox", { name: "Chapter" }).locator("option").allInnerTexts();
  console.log(JSON.stringify(chapters));
  check(chapters.includes("The beginning") && chapters.includes("The end"), "its table of contents names the chapters", chapters);
  await page.getByRole("combobox", { name: "Chapter" }).selectOption({ label: "The beginning" });
  const pandoc = page.getByRole("article", { name: "The beginning" });
  await pandoc.waitFor();
  const ptext = await pandoc.innerText();
  check(/Once upon a time there was a real book/.test(ptext) && /first/.test(ptext) && /A quote/.test(ptext), "it reads as text", ptext.slice(0, 200));
  await page.waitForFunction(() => [...document.querySelectorAll("article img")].every((i) => i.complete && i.naturalWidth > 0) && document.querySelectorAll("article img").length > 0, null, { timeout: 15000 });
  check(true, "its picture is decoded");
  await page.getByRole("combobox", { name: "Chapter" }).selectOption({ label: "The end" });
  await page.getByRole("article", { name: "The end" }).waitFor();
  await page.waitForFunction(() => [...document.querySelectorAll("article img")].every((i) => i.complete && i.naturalWidth > 0) && document.querySelectorAll("article img").length > 0, null, { timeout: 15000 });
  check(/Done — é/.test(await page.getByRole("article", { name: "The end" }).innerText()), "entities are text, and the svg of its last chapter is decoded");
  await page.screenshot({ path: "/shots/files-pandoc.png" });
  await page.getByRole("button", { name: "Back to the files" }).click();
  await page.getByText("Files in this release").waitFor();
  check((await page.evaluate(() => window.__viol)).length === 0, "no Content Security Policy violation", await page.evaluate(() => window.__viol));

  // ---- two films: one plays, back to the list, the other plays ----
  await start("Demo.Film.2020.1080p.WEB.TWO-FILMS");
  await page.waitForFunction(() => { const e = document.querySelector("video"); return e && e.currentTime > 0.3; }, null, { timeout: 40000 });
  check(true, "a release with a video plays at once");
  await page.getByRole("button", { name: "Browse files" }).click();
  await page.getByText("Files in this release").waitFor();
  check(await page.locator("video[playsinline]").count() === 0, "the list replaces the player");
  await page.getByRole("button", { name: "Play Demo.Film.B.mkv" }).click();
  await page.waitForFunction(() => { const e = document.querySelector("video"); return e && e.currentTime > 0.3; }, null, { timeout: 40000 });
  check(true, "the film picked from the list plays");
  await page.screenshot({ path: "/shots/files-second-film.png" });
  check((await page.evaluate(() => window.__viol)).length === 0, "no Content Security Policy violation after playing");
  check(problems.length === 0, "no console errors", problems.slice(0, 4));
  await browser.close();
  process.exit(fails.length ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(1); });
