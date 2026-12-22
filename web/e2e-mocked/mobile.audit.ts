import { expect, test, type Page } from "@playwright/test";
import { mount, overflow } from "./harness";
import { responseOf, synth } from "./synth";

// What a phone does that a narrow window does not: it lies on its side, its keyboard takes half
// the screen, iOS zooms into small fields, and a finger scrolls the first thing it lands on.
const ROUTES = [
  "/",
  "/library",
  "/library/1",
  "/nzb-library",
  "/findings",
  "/activity",
  "/history",
  "/downloads",
  "/downloads/claims",
  "/streams",
  "/logs",
  "/add",
  "/upcoming",
  "/discovery",
  "/indexers",
  "/indexers/sync",
  "/indexers/import",
  "/indexers/clients",
  "/indexers/search",
  "/indexers/requests",
  "/indexers/requests/arr/1",
  "/indexers/cache",
  "/indexers/stats",
  "/indexers/filter",
  "/smart-indexing",
  "/smart-indexing/stats",
  "/titles",
  "/instances",
  "/instances/1",
  "/instances/1?tab=settings",
  "/instances/1?tab=assignments",
  "/instances/1?tab=preflight",
  "/targets",
  "/targets/1",
  "/watch/abc",
  "/settings",
  "/settings/account",
  "/settings/connections",
  "/settings/access",
  "/settings/data",
  "/settings/system",
];

/** Text fields iOS would zoom into (under 16px), as "name size". */
const zooming = (page: Page) =>
  page.evaluate(() =>
    [
      ...document.querySelectorAll<HTMLElement>(
        "input:not([type=hidden], [type=checkbox], [type=radio], [type=range], [type=file]), select, textarea",
      ),
    ]
      .filter((f) => f.offsetWidth > 1 && parseFloat(getComputedStyle(f).fontSize) < 16)
      .map((f) => `${f.getAttribute("name") ?? f.id} ${getComputedStyle(f).fontSize}`),
  );

/** 200 findings, enough to scroll for a while. */
function manyItems() {
  const r = responseOf("GET", "/items") as { schema: unknown };
  const base = synth(r.schema as never, "items") as { items: Record<string, unknown>[] };
  const items = Array.from({ length: 200 }, (_, i) => ({
    ...base.items[i % base.items.length]!,
    id: i + 1,
    title: `Film ${i + 1}`,
  }));
  return { ...base, items, next_cursor: null };
}

for (const [name, viewport] of [
  ["phone", { width: 390, height: 844 }],
  ["small phone", { width: 320, height: 568 }],
  ["phone on its side", { width: 844, height: 390 }],
  ["small phone on its side", { width: 667, height: 375 }],
] as const)
  test.describe(name, () => {
    test.use({ hasTouch: true, isMobile: true, viewport });

    test("every page fits, has the bottom bar and no field iOS zooms into", async ({ page }) => {
      test.setTimeout(300_000);
      await mount(page);
      const out: string[] = [];
      for (const route of ROUTES) {
        await page.goto(route);
        await page.waitForTimeout(900);
        const o = await overflow(page);
        if (o > 0) out.push(`${route}: page overflow ${o}px`);
        for (const f of await zooming(page)) out.push(`${route}: iOS zooms into ${f}`);
        const dock = page.getByRole("navigation", { name: "Quick links" });
        if (!(await dock.isVisible())) out.push(`${route}: no bottom bar`);
        if (process.env.SHOTS)
          await page.screenshot({
            path: `${process.env.SHOTS}/${name.replace(/ /g, "-")}${route.replace(/[^a-z0-9]+/gi, "_")}.png`,
          });
      }
      expect(out).toEqual([]);
    });
  });

test.describe("on its side", () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 844, height: 390 } });

  test("the bars leave the height to the page", async ({ page }) => {
    await mount(page);
    await page.goto("/history");
    await expect(page.getByRole("complementary")).toBeHidden();
    const dock = page.getByRole("navigation", { name: "Quick links" });
    expect((await dock.boundingBox())!.height).toBeLessThanOrEqual(44);
    // A count never covers the name beside its icon.
    const clear = await dock.evaluate((el) =>
      [...el.querySelectorAll("a")].every((a) => {
        const count = a.querySelector("[class*=navCount]")?.getBoundingClientRect();
        const range = document.createRange();
        range.selectNode(a.querySelector("span")!.firstChild!);
        return !count || count.right <= range.getBoundingClientRect().left;
      }),
    );
    expect(clear).toBe(true);
    // The top bar scrolls away with the page, once its charts have made it long enough to scroll.
    await expect
      .poll(() => page.evaluate(() => (window.scrollTo(0, 600), window.scrollY)))
      .toBe(600);
    await expect(page.getByRole("button", { name: "Go to" })).not.toBeInViewport();
  });
});

test.describe("a list", () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 664 } });

  test("of findings scrolls with the page, to its end and back to its place", async ({ page }) => {
    await mount(page, { "GET /items": manyItems() });
    await page.goto("/findings");
    const grid = page.getByRole("grid", { name: "Findings" });
    await expect(grid.getByText("Film 1", { exact: false }).first()).toBeVisible();
    // No box inside the page to catch the finger.
    expect(await grid.evaluate((g) => getComputedStyle(g).overflowY)).toBe("visible");
    const inView = () =>
      page.evaluate(
        () =>
          [...document.querySelectorAll<HTMLElement>("[role=row][data-index]")].filter((r) => {
            const b = r.getBoundingClientRect();
            return b.bottom > 100 && b.top < innerHeight - 100;
          }).length,
      );
    for (const y of [3000, 9000, 20000]) {
      await page.evaluate((to) => window.scrollTo(0, to), y);
      await expect.poll(inView).toBeGreaterThan(0);
    }
    // The selection's actions stand under the top bar, in two lines.
    await grid.getByRole("checkbox").nth(8).tap();
    const bar = page.getByRole("region", { name: "Bulk actions" });
    await expect(bar).toBeInViewport({ ratio: 1 });
    expect((await bar.boundingBox())!.height).toBeLessThanOrEqual(110);
    await bar.getByRole("button", { name: "Clear selection" }).click();

    const at = await page.evaluate(() => window.scrollY);
    expect(at).toBeGreaterThan(10_000);
    await page.getByRole("link", { name: /^Library/ }).tap();
    await expect(page.getByRole("heading", { level: 1, name: "Library" })).toBeVisible();
    await page.goBack();
    await expect.poll(() => page.evaluate(() => window.scrollY)).toBeGreaterThan(at - 100);
    await expect.poll(inView).toBeGreaterThan(0);

    // The last card ends above the bottom bar.
    await expect(async () => {
      await page.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight));
      await expect(page.locator('[role=row][data-index="199"]')).toBeInViewport();
    }).toPass();
    const dock = (await page.getByRole("navigation", { name: "Quick links" }).boundingBox())!;
    const last = (await page.locator('[role=row][data-index="199"]').boundingBox())!;
    expect(last.y + last.height).toBeLessThanOrEqual(dock.y);
  });

  test("of log lines fills the screen once the filters are scrolled past", async ({ page }) => {
    await mount(page);
    await page.goto("/logs");
    await page.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight));
    const card = page.locator("[class*=_card_]").last();
    // 664px less the two bars (61 + 56).
    expect((await card.boundingBox())!.height).toBeGreaterThan(500);
  });
});

test.describe("a dialog", () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 664 } });
  const typing = (page: Page) =>
    page.evaluate(() => document.activeElement?.matches("input, textarea") ?? false);

  test("of many fields opens without the keyboard over it; a short one is typed in at once", async ({
    page,
  }) => {
    await mount(page);
    await page.goto("/indexers");
    await page.getByRole("button", { name: /Add indexer/ }).tap();
    await expect(page.getByRole("dialog")).toBeVisible();
    expect(await typing(page)).toBe(false);
    expect(await zooming(page)).toEqual([]);
    await page.goto("/settings/access");
    await page.getByRole("button", { name: /Add user/ }).tap();
    await expect(page.getByRole("dialog")).toBeVisible();
    expect(await typing(page)).toBe(true);
  });

  test("named after a release does not scroll sideways", async ({ page }) => {
    await mount(page);
    await page.goto("/titles");
    await page
      .getByRole("button", { name: /^Titles of Serie/ })
      .first()
      .tap();
    const dialog = page.getByRole("dialog");
    await expect(dialog).toBeVisible();
    expect(await dialog.evaluate((d) => d.scrollWidth - d.clientWidth)).toBeLessThanOrEqual(0);
  });
});

test("signing in: a phone does not capitalise the user name", async ({ page }) => {
  await mount(page, { "GET /auth/me": { __status: 401 } });
  await page.goto("/");
  await expect(page.getByLabel("Username")).toHaveAttribute("autocapitalize", "none");
});
