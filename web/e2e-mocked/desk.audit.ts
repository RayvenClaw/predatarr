// Faults the 2026-12-22 desktop and tablet round found, each measured where it was: a page the
// sidebar leaves little room, tables whose buttons were out of view, and rules that no longer
// reached their element.
import { expect, test, type Page } from "@playwright/test";
import { mount, overflow, setTheme } from "./harness";

const WIDTHS = [768, 800, 900, 960, 1024, 1200];

for (const route of [
  "/downloads/claims",
  "/titles",
  "/streams",
  "/indexers/sync",
  "/settings/connections",
  "/settings/account",
  "/settings/data",
])
  test(`${route}: no sideways overflow and every table button in view, 768 to 1200 px`, async ({
    page,
  }) => {
    await mount(page);
    const out: string[] = [];
    for (const width of WIDTHS) {
      await page.setViewportSize({ width, height: 900 });
      await page.goto(route);
      await expect(page.getByRole("table").first()).toBeVisible();
      if ((await overflow(page)) > 0) out.push(`${width}: the page overflows`);
      // Streams' ten columns may scroll in their card above the card layout; they hold no button.
      const hidden = await page.evaluate(() =>
        [...document.querySelectorAll("main table button")]
          .filter((b) => {
            const wrap = b.closest("table")!.parentElement!.getBoundingClientRect();
            return b.getBoundingClientRect().right > wrap.right + 1;
          })
          .map((b) => b.textContent),
      );
      if (hidden.length) out.push(`${width}: out of view: ${hidden.join(", ")}`);
    }
    expect(out).toEqual([]);
  });

/** Pixels between the end of `above` and the start of the first `below` after it. */
const gap = (page: Page, card: string, above: string, below: string) =>
  page.getByRole("region", { name: card, exact: true }).evaluate(
    (el, [a, b]) => {
      const first = [...el.querySelectorAll(a!)].at(-1)!.getBoundingClientRect();
      return el.querySelector(b!)!.getBoundingClientRect().top - first.bottom;
    },
    [above, below],
  );

test("settings: buttons and bars keep clear of the text above them", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await mount(page);
  await page.goto("/settings/account");
  await expect(page.getByRole("button", { name: "New recovery codes" })).toBeVisible();
  expect(await gap(page, "Two-factor sign-in", "p", "button")).toBeGreaterThanOrEqual(8);
  await page.goto("/settings/data");
  await expect(page.getByRole("button", { name: "Measure again" })).toBeVisible();
  expect(await gap(page, "Storage", "p", "button")).toBeGreaterThanOrEqual(8);
  // One line under each row: a cell laid out as a grid ended above the others.
  const ends = await page
    .getByRole("table", { name: "What uses the space" })
    .locator("tbody tr")
    .first()
    .evaluate((tr) => [...tr.children].map((c) => Math.round(c.getBoundingClientRect().bottom)));
  expect(new Set(ends).size).toBe(1);
});

test("add a title: the search, its kind and its button share one row", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await mount(page);
  await page.goto("/add");
  const kind = page.getByRole("combobox", { name: "Look for" });
  const a = (await kind.boundingBox())!;
  const b = (await page.getByRole("button", { name: "Search", exact: true }).boundingBox())!;
  expect(Math.abs(a.y + a.height / 2 - (b.y + b.height / 2))).toBeLessThanOrEqual(1);
});

test("indexers: a card's tick box starts where the lines under it do", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await mount(page);
  await page.goto("/indexers");
  const box = page.getByRole("checkbox", { name: /^Choose Radarr/ });
  await expect(box).toBeVisible();
  const off = await box.evaluate((el) => {
    const main = el.closest("[class*=rowMain]")!;
    return el.getBoundingClientRect().left - main.getBoundingClientRect().left;
  });
  expect(Math.abs(off)).toBeLessThanOrEqual(1);
});

test("library: the Unmonitored mark reads in the light theme over an empty poster", async ({
  page,
}) => {
  await setTheme(page, "light");
  await mount(page);
  await page.goto("/library");
  const alpha = await page
    .getByTitle("Unmonitored")
    .first()
    .evaluate((el) => Number(getComputedStyle(el).backgroundColor.match(/[\d.]+(?=\))/)![0]));
  // White on black at 72% over white is 8.9:1; the 45% overlay it had was 3.3:1.
  expect(alpha).toBeGreaterThanOrEqual(0.7);
});

test("sidebar on a laptop: Indexing open fits 768 px without scrolling", async ({ page }) => {
  await page.setViewportSize({ width: 1366, height: 768 });
  await mount(page);
  await page.goto("/indexers/search");
  const nav = page.getByRole("navigation", { name: "Main" });
  await expect(nav.getByRole("link", { name: "Answer statistics" })).toBeVisible();
  const hidden = await nav.evaluate((el) => {
    const list = [el, ...el.querySelectorAll("*")].find(
      (n) => getComputedStyle(n).overflowY === "auto",
    )!;
    return list.scrollHeight - list.clientHeight;
  });
  expect(hidden).toBeLessThanOrEqual(0);
});

test("dialogs: two fields side by side start on one line, whatever their hints", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await mount(page);
  const top = async (label: string) =>
    (await page.getByRole("dialog").getByLabel(label, { exact: true }).boundingBox())!.y;
  await page.goto("/indexers/clients");
  await page.getByRole("button", { name: /Add client/ }).click();
  expect(await top("Searches per day")).toBeCloseTo(await top("Downloads per day"), 0);
  await page.goto("/indexers");
  await page.getByRole("button", { name: /Add indexer/ }).click();
  expect(await top("Search limit counts")).toBeCloseTo(await top("Download limit counts"), 0);
});

test("NZB gallery: an opened NZB has its Previous and Next in view", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  const kept = (n: number) => ({
    key: n.toString(16).padStart(64, "0"),
    name: `Release.${n}`,
    indexer: "Geek",
    indexer_id: 1,
    files: 1,
    posted_bytes: 1e9,
    nzb_bytes: 1,
    kept_at: 1_760_000_000 + n,
    library_id: null,
    images: [],
  });
  await mount(page, { "GET /kept-nzbs": [kept(1), kept(2)], "GET /nzb-library": [] });
  await page.goto("/nzb-library");
  await page.getByRole("button", { name: "Search all NZBs" }).click();
  await page.getByRole("combobox", { name: "View" }).selectOption("gallery");
  await page.getByRole("button", { name: "Open Release.2" }).click();
  await expect(page.getByRole("button", { name: "Next", exact: true })).toBeInViewport({
    ratio: 1,
  });
});
