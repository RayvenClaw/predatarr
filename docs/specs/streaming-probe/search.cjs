// The rebuilt manual search in a real Chromium (docs/specs/indexer-proxy.md §8.7): an indexer with 344
// releases served 100 a page is read completely, and the table sorts, filters, searches and pages
// them on the server. Exit code 1 when a check fails.
const { chromium } = require("@playwright/test");
const BASE = process.env.BASE || "http://127.0.0.1:18797";
const TOTAL = 344;
const fails = [];
const check = (ok, what, extra) => { console.log(ok ? "ok  " : "FAIL", what, extra === undefined ? "" : JSON.stringify(extra)); if (!ok) fails.push(what); };
const text = (page) => page.locator("main").innerText().then((t) => t.replace(/\s+/g, " "));
const rows = (page) => page.locator("tbody tr").count();
const first = (page, n = 3) => page.locator("tbody tr th").evaluateAll((els, n) => els.slice(0, n).map((e) => e.innerText.split("\n")[0]), n);
const sizeOf = (s) => { const m = /([\d.]+)\s*(KB|MB|GB|TB)/i.exec(s); return m ? parseFloat(m[1]) * { KB: 1024, MB: 1024 ** 2, GB: 1024 ** 3, TB: 1024 ** 4 }[m[2].toUpperCase()] : NaN; };
const sizes = (page) => page.locator("tbody tr").evaluateAll((trs) => trs.map((tr) => [...tr.querySelectorAll("td")].map((td) => td.innerText).find((t) => /\d\s?(KB|MB|GB|TB)\b/i.test(t)) || ""));

async function newPage(browser, viewport) {
  const ctx = await browser.newContext({ baseURL: BASE, viewport, isMobile: viewport.width < 500, hasTouch: viewport.width < 500 });
  const page = await ctx.newPage();
  const problems = [];
  page.on("pageerror", (e) => problems.push("pageerror: " + e.message));
  page.on("console", (m) => { if (m.type() === "error") problems.push("console: " + m.text().slice(0, 200)); });
  await page.addInitScript(() => { window.__viol = []; document.addEventListener("securitypolicyviolation", (e) => window.__viol.push(e.violatedDirective)); });
  page.__reqs = [];
  page.on("request", (r) => page.__reqs.push(r.method() + " " + r.url().replace(/^https?:\/\/[^/]+/, "")));
  await ctx.request.post("/api/v1/auth/login", { data: { username: "admin", password: "demo-password-123" }, headers: { Origin: BASE } });
  return { ctx, page, problems };
}

async function search(page) {
  await page.goto("/indexers/search");
  await page.getByPlaceholder("Title, release name, anything…").fill("Demo Film");
  await page.getByRole("button", { name: "Search" }).first().click();
  await page.getByText(new RegExp(`${TOTAL} releases`)).first().waitFor({ timeout: 30000 });
}

async function desktop(browser) {
  const { ctx, page, problems } = await newPage(browser, { width: 1440, height: 900 });
  await search(page);
  const t = await text(page);
  check(t.includes(`${TOTAL} releases from 1 indexer`), "every release of the indexer is collected, not just the first 100", t.match(/\d+ releases from \d+ indexer/)?.[0]);
  check(/4 pages/.test(t), "the indexer was paged through (4 pages of up to 100)");
  check(page.__reqs.some((r) => r.startsWith("POST /api/v1/search")), "the search is started with POST /search");
  check((await rows(page)) === 50, "the table shows a page of 50 rows");
  check(/1–50 of 344/.test(t) && /Page 1 of 7/.test(t), "the pager says where the rows are", t.match(/1–50 of \d+/)?.[0]);
  const headers = await page.locator("thead th").allInnerTexts();
  check(["Title", "Indexer", "Age", "Size", "Resolution", "Source", "Codec", "Group", "Grabs", "Actions"].every((h) => headers.some((x) => x.includes(h))), "the usual columns are there", headers);

  // Sorting is done by the server: the biggest first, then the smallest first.
  await page.getByRole("columnheader", { name: /^Size/ }).getByRole("button").click();
  await page.waitForFunction(() => document.querySelector("th[aria-sort]:not([aria-sort=none])")?.innerText.includes("Size"));
  await page.waitForTimeout(900);
  let s = (await sizes(page)).map(sizeOf);
  check(s.every((v, i) => i === 0 || s[i - 1] >= v), "sorted by size, biggest first", s.slice(0, 5));
  await page.getByRole("columnheader", { name: /^Size/ }).getByRole("button").click();
  await page.waitForFunction(() => document.querySelector("th[aria-sort=ascending]")?.innerText.includes("Size"));
  await page.waitForTimeout(900);
  s = (await sizes(page)).map(sizeOf);
  check(s.every((v, i) => i === 0 || s[i - 1] <= v), "and smallest first on a second click", s.slice(0, 5));
  await page.getByRole("columnheader", { name: /^Age/ }).getByRole("button").click();

  // The text box: words, an exclusion, a phrase.
  const box = page.getByRole("searchbox", { name: "Search the results" });
  await box.fill("2160p -xvid");
  await page.waitForFunction(() => /of \d+ \(\d+ in this search\)|\bof \d+/.test(document.body.innerText));
  await page.waitForTimeout(900);
  const titles = await page.locator("tbody tr th").evaluateAll((els) => els.map((e) => e.innerText));
  check(titles.length > 0 && titles.every((x) => /2160p/i.test(x) && !/xvid/i.test(x)), "the text query keeps words and drops -excluded ones", titles.length);
  const matched = Number((/of (\d+)/.exec(await text(page)) || [])[1]);
  check(matched > 0 && matched < TOTAL, "and the pager counts what matched", matched);
  await box.fill("");
  await page.waitForTimeout(900);

  // A facet from the server's counts, and clearing it.
  await page.getByRole("button", { name: /^Filters/ }).click();
  await page.getByRole("checkbox", { name: /1080p/ }).first().check();
  await page.waitForTimeout(900);
  const t2 = await text(page);
  check(/1–50 of 88/.test(t2) || /1–50 of \d+/.test(t2) && /88/.test(t2), "choosing 1080p narrows the table to its 88 releases", t2.match(/\d+–\d+ of \d+/)?.[0]);
  const res = await page.locator("tbody tr").evaluateAll((trs) => trs.map((tr) => tr.innerText).filter((x) => !/1080p/i.test(x)).length);
  check(res === 0, "every row left is 1080p");
  check(await page.getByRole("button", { name: /clear all/i }).count() > 0, "the filter shows as a chip with a Clear all");
  await page.getByRole("button", { name: /clear all/i }).first().click();
  await page.waitForTimeout(900);
  check(/of 344/.test(await text(page)), "Clear all brings back all 344");

  // Page size and the last page.
  await page.getByRole("combobox", { name: /rows per page/i }).selectOption("100");
  await page.waitForTimeout(900);
  check((await rows(page)) === 100, "100 rows a page");
  await page.getByRole("button", { name: "Last page" }).first().click();
  await page.waitForTimeout(900);
  check((await rows(page)) === 44, "the last page holds the remaining 44", await rows(page));

  // A visit to a stream and back keeps the whole view.
  await page.getByRole("combobox", { name: /rows per page/i }).selectOption("50");
  await page.getByRole("searchbox", { name: "Search the results" }).fill("AV1");
  await page.waitForTimeout(1200);
  await page.getByRole("button", { name: /^Play Demo\.Film\.2020\.1080p\.WEB\.AV1-FLAC/ }).first().click();
  await page.waitForURL(/\/watch\//, { timeout: 20000 });
  await page.goBack();
  await page.getByRole("searchbox", { name: "Search the results" }).waitFor({ timeout: 20000 });
  await page.waitForTimeout(1500);
  check((await page.getByRole("searchbox", { name: "Search the results" }).inputValue()) === "AV1", "back from a stream the text filter is still there");
  check((await rows(page)) > 0 && /of \d+/.test(await text(page)), "and the table is back");

  check((await page.evaluate(() => window.__viol)).length === 0, "no Content Security Policy violation");
  check(problems.length === 0, "no console or page errors", problems.slice(0, 4));
  await page.screenshot({ path: "/shots/s-desktop.png" });
  await ctx.close();
}

async function phone(browser) {
  const { ctx, page, problems } = await newPage(browser, { width: 390, height: 844 });
  await search(page);
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
  check(overflow <= 0, "the phone page does not scroll sideways (the table scrolls inside its box)", overflow);
  const box = await page.locator("tbody tr").first().boundingBox();
  check(!!box, "rows are there on a phone");
  const tiny = await page.locator("tbody tr").first().locator("a, button").evaluateAll((els) => els.map((e) => { const r = e.getBoundingClientRect(); return r.height; }).filter((h) => h > 0 && h < 40));
  check(tiny.length === 0, "row actions are touch-sized", tiny);
  await page.screenshot({ path: "/shots/s-phone.png" });
  check(problems.length === 0, "phone: no console errors", problems.slice(0, 3));
  await ctx.close();
}

(async () => {
  const browser = await chromium.launch({ args: ["--no-sandbox"] });
  try { await desktop(browser); } catch (e) { check(false, "desktop flow finished: " + e.message.split("\n")[0]); }
  await new Promise((r) => setTimeout(r, 1000));
  try { await phone(browser); } catch (e) { check(false, "phone flow finished: " + e.message.split("\n")[0]); }
  await browser.close();
  console.log(fails.length ? `${fails.length} FAILED: ${fails.join("; ")}` : "all checks passed");
  process.exit(fails.length ? 1 : 0);
})();
