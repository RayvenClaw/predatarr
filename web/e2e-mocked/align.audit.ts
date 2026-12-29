// What the 2026-12-23 round found out of line, each measured where it was: text beside buttons,
// headings of one row, controls cut or left out of view.
import { expect, test, type Locator, type Page } from "@playwright/test";
import { mount } from "./harness";

const desktop = { width: 1280, height: 900 };
const phone = { width: 390, height: 844 };

async function open(page: Page, route: string, size = desktop) {
  await page.setViewportSize(size);
  await mount(page);
  await page.goto(route);
}

/** The vertical middle of an element. */
const middle = async (l: Locator) => {
  const b = (await l.boundingBox())!;
  return b.y + b.height / 2;
};

/** The spread of a list of numbers. */
const spread = (xs: number[]) => Math.max(...xs) - Math.min(...xs);

for (const route of [
  "/history",
  "/nzb-library",
  "/settings/account",
  "/settings/connections",
  "/settings/access",
  "/settings/data",
  "/settings/system",
])
  test(`${route}: a table row's text stands level with its buttons`, async ({ page }) => {
    await open(page, route);
    await expect(page.locator("main tbody button").first()).toBeVisible();
    const off = await page.evaluate(() => {
      /** The middle of the first line of text in a cell. */
      const line = (cell: Element) => {
        const walk = document.createTreeWalker(cell, NodeFilter.SHOW_TEXT);
        while (walk.nextNode()) {
          if (!walk.currentNode.textContent?.trim()) continue;
          const range = document.createRange();
          range.selectNodeContents(walk.currentNode);
          const r = range.getClientRects()[0];
          if (r && r.width > 1) return r.top + r.height / 2;
        }
        return null;
      };
      return [...document.querySelectorAll("main tbody tr")]
        .filter((tr) => tr.querySelector("td:last-child :is(button, a[class*=button])"))
        .map((tr) => {
          const mids = [...tr.children].map(line).filter((m) => m !== null);
          return Math.max(...mids) - Math.min(...mids);
        });
    });
    expect(off.length).toBeGreaterThan(0);
    // A pixel for the fonts' different sizes; it was five.
    expect(Math.max(...off)).toBeLessThanOrEqual(2);
  });

test("findings: every column heading has one size", async ({ page }) => {
  await open(page, "/findings");
  const heads = page.getByRole("columnheader").filter({ hasText: /\w/ });
  await expect(heads.first()).toBeVisible();
  const sizes = await heads.evaluateAll((els) => els.map((e) => getComputedStyle(e).fontSize));
  expect(sizes.length).toBeGreaterThan(5);
  expect(new Set(sizes).size).toBe(1);
});

for (const height of [800, 1000])
  test(`sidebar at ${height} px: the connection icon is level with the mark`, async ({ page }) => {
    await open(page, "/", { width: 1280, height });
    const row = page.locator("[class*=brandRow]");
    const icon = row.getByRole("link", { name: /^Connections:/ });
    await expect(icon).toBeVisible();
    const mark = await middle(row.locator("svg").first());
    expect(Math.abs(mark - (await middle(icon)))).toBeLessThanOrEqual(1);
  });

test("sidebar: the first link's focus ring is whole", async ({ page }) => {
  await open(page, "/");
  const link = page
    .getByRole("navigation", { name: "Main" })
    .getByRole("link", { name: "Dashboard" });
  await expect(link).toBeVisible();
  const room = await link.evaluate((a) => {
    let box: Element = a;
    while (getComputedStyle(box).overflowY !== "auto") box = box.parentElement!;
    return a.getBoundingClientRect().top - box.getBoundingClientRect().top;
  });
  // A line of 2 px, 2 px away from the link.
  expect(room).toBeGreaterThanOrEqual(4);
});

test("tabs: the chosen tab's line is not cut by the box that scrolls", async ({ page }) => {
  await open(page, "/instances/1");
  const list = page.getByRole("tablist").first();
  await expect(list).toBeVisible();
  const cut = await list.evaluate((el) => {
    const tab = el.querySelector("[aria-selected=true]")!.getBoundingClientRect();
    return tab.bottom - (el.getBoundingClientRect().top + el.clientTop + el.clientHeight);
  });
  expect(cut).toBeLessThanOrEqual(0.1);
});

for (const width of [768, 800, 1024, 1100])
  test(`nzb library at ${width} px: every row button is in view`, async ({ page }) => {
    await open(page, "/nzb-library", { width, height: 900 });
    const table = page.getByRole("table", { name: "Saved NZB files" });
    await expect(table).toBeVisible();
    const hidden = await table.evaluate((t) => {
      const box = t.parentElement!.getBoundingClientRect();
      return [...t.querySelectorAll("button, a")]
        .filter((b) => b.getBoundingClientRect().right > box.right + 1)
        .map((b) => b.textContent);
    });
    expect(hidden).toEqual([]);
  });

test("targets: Export ends the line of the name in every row", async ({ page }) => {
  await open(page, "/targets");
  const buttons = page.getByRole("button", { name: "Export", exact: true });
  const names = page.getByRole("main").getByRole("heading", { level: 2 });
  await expect(buttons.first()).toBeVisible();
  const n = await buttons.count();
  const rights: number[] = [];
  for (let i = 0; i < n; i++) {
    const off = (await middle(buttons.nth(i))) - (await middle(names.nth(i)));
    expect(Math.abs(off), `row ${i}`).toBeLessThanOrEqual(1);
    const b = (await buttons.nth(i).boundingBox())!;
    rights.push(b.x + b.width);
  }
  expect(spread(rights)).toBeLessThanOrEqual(1);
});

test("dashboard on a phone: the counts of a row are equally high", async ({ page }) => {
  await open(page, "/", phone);
  const tiles = page.locator("main [class*=countLabel]").locator("xpath=..");
  await expect(tiles.first()).toBeVisible();
  const boxes = await tiles.evaluateAll((els) =>
    els.map((e) => {
      const r = e.getBoundingClientRect();
      return { top: Math.round(r.top), height: Math.round(r.height) };
    }),
  );
  const rows = Map.groupBy(boxes, (b) => b.top);
  for (const row of rows.values()) expect(spread(row.map((b) => b.height))).toBeLessThanOrEqual(1);
});

test("why stuck: counts of cards side by side are level", async ({ page }) => {
  await open(page, "/stuck");
  const counts = page.locator("[class*=causeCount]");
  await expect(counts.first()).toBeVisible();
  const tops = await counts.evaluateAll((els) => els.map((e) => e.getBoundingClientRect().top));
  expect(tops.length).toBeGreaterThan(1);
  expect(spread(tops)).toBeLessThanOrEqual(0.5);
});

test("request log: no filter cuts its own standing choice", async ({ page }) => {
  await open(page, "/indexers/requests");
  const selects = page.getByRole("main").getByRole("combobox");
  await expect(selects.first()).toBeVisible();
  const cut = await selects.evaluateAll((els) =>
    els
      .map((el) => el as HTMLSelectElement)
      .filter((el) => {
        const cs = getComputedStyle(el);
        const pen = document.createElement("canvas").getContext("2d")!;
        pen.font = `${cs.fontWeight} ${cs.fontSize} ${cs.fontFamily}`;
        const room = el.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight);
        return pen.measureText(el.selectedOptions[0]!.text).width > room;
      })
      .map((el) => el.selectedOptions[0]!.text),
  );
  expect(cut).toEqual([]);
});

for (const [what, route, button] of [
  ["add a user", "/settings/access", "Add user"],
  ["detach", "/instances/1", "Detach from Radarr"],
  ["add an indexer", "/indexers", "Add indexer"],
] as const)
  test(`dialog "${what}": its ✕ is level with the title`, async ({ page }) => {
    await open(page, route);
    await page.getByRole("button", { name: button }).click();
    const dialog = page.getByRole("dialog");
    const title = dialog.getByRole("heading").first();
    const close = dialog.getByRole("button", { name: "Close", exact: true });
    await expect(close).toBeVisible();
    expect(Math.abs((await middle(close)) - (await middle(title)))).toBeLessThanOrEqual(1);
  });

test.describe("touch", () => {
  test.use({ hasTouch: true, isMobile: true, viewport: phone });

  test("activity: a row's instance is level with its time", async ({ page }) => {
    await open(page, "/activity", phone);
    const time = page.locator("main [class*=when]").first();
    const link = page.getByRole("main").getByRole("link", { name: "Radarr" }).first();
    await expect(time).toBeVisible();
    // The words, not the link's box, which is higher for a finger.
    const words = await link.evaluate((a) => {
      const range = document.createRange();
      range.selectNodeContents(a);
      const r = range.getBoundingClientRect();
      return r.top + r.height / 2;
    });
    expect(Math.abs(words - (await middle(time)))).toBeLessThanOrEqual(2);
  });
});

/** Where the first words in an element begin and end, without the padding around them. */
const words = (l: Locator) =>
  l.evaluate((el) => {
    const range = document.createRange();
    range.selectNodeContents(el);
    const r = range.getBoundingClientRect();
    return { left: r.left, right: r.right, middle: r.top + r.height / 2 };
  });

for (const route of ["/settings/access", "/settings/connections"])
  test(`${route}: a card's table starts where the card's title does`, async ({ page }) => {
    await open(page, route);
    const card = page
      .locator("main section")
      .filter({ has: page.locator("table") })
      .first();
    const title = await words(card.getByRole("heading").first());
    const cell = await words(card.locator("th").first());
    expect(Math.abs(cell.left - title.left)).toBeLessThanOrEqual(1);
  });

test("findings drawer: the title's first line is level with ✕", async ({ page }) => {
  await open(page, "/findings?item=1");
  const drawer = page.getByRole("dialog");
  const close = drawer.getByRole("button", { name: "Close details" });
  await expect(close).toBeVisible();
  const line = await drawer
    .getByRole("heading")
    .first()
    .evaluate((h) => {
      const range = document.createRange();
      range.selectNodeContents(h);
      const r = range.getClientRects()[0]!;
      return r.top + r.height / 2;
    });
  expect(Math.abs((await middle(close)) - line)).toBeLessThanOrEqual(2);
});

test("nzb library: a row's box is level with its buttons", async ({ page }) => {
  await open(page, "/nzb-library");
  const row = page
    .locator("main tbody tr")
    .filter({ has: page.getByRole("checkbox") })
    .first();
  await expect(row).toBeVisible();
  const box = await middle(row.getByRole("checkbox"));
  expect(Math.abs(box - (await middle(row.getByRole("button").last())))).toBeLessThanOrEqual(1);
});
