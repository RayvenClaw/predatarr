import { expect, test, type Page } from "@playwright/test";
import { mount } from "./harness";

// Checks for the 2026-11-11 visual round; each failed on the build before it.
const desktop = { width: 1280, height: 800 };
const phone = { width: 390, height: 844 };

async function open(page: Page, route: string, size = desktop) {
  await page.setViewportSize(size);
  await mount(page);
  await page.goto(route);
}

/** The spread of a list of numbers. */
const spread = (xs: number[]) => Math.max(...xs) - Math.min(...xs);

test("dashboard: problems have no bullets and their sentences start at one edge", async ({
  page,
}) => {
  await open(page, "/");
  const items = page.getByRole("region", { name: "Needs attention" }).getByRole("listitem");
  await expect(items.first()).toBeVisible();
  const m = await items.evaluateAll((lis) =>
    lis.map((li) => ({
      mark: getComputedStyle(li.parentElement!).listStyleType,
      left: li.querySelector("a")!.getBoundingClientRect().left,
    })),
  );
  expect(m.length).toBeGreaterThan(1);
  expect(new Set(m.map((x) => x.mark))).toEqual(new Set(["none"]));
  expect(spread(m.map((x) => x.left))).toBeLessThanOrEqual(1);
});

for (const [name, size] of [
  ["desktop", desktop],
  ["phone", phone],
] as const)
  test(`nzb library ${name}: a row shows at most four actions, the rest in its menu`, async ({
    page,
  }) => {
    await open(page, "/nzb-library", size);
    const more = page.getByRole("button", { name: /^More actions for/ });
    await expect(more.first()).toBeVisible();
    const n = await more.count();
    for (let i = 0; i < n; i++) {
      const tops = await more
        .nth(i)
        .evaluate((b) =>
          [...b.parentElement!.querySelectorAll(":scope > a, :scope > button")].map(
            (c) => c.getBoundingClientRect().top,
          ),
        );
      expect(tops.length).toBeLessThanOrEqual(4);
      // A phone may wrap the fourth, "Find a replacement"; a desktop row is one line.
      if (name === "desktop") expect(spread(tops)).toBeLessThanOrEqual(1);
    }
    await more.first().click();
    await expect(page.getByRole("menuitem", { name: "Delete…" })).toBeVisible();
    await page.screenshot({ path: `${process.env.SHOTS ?? "/tmp"}/look-nzb-${name}.png` });
  });

test("indexers: every card keeps its buttons on the title's line", async ({ page }) => {
  await open(page, "/indexers");
  const cards = page.getByRole("list", { name: "Indexer list" }).getByRole("listitem");
  await expect(cards.first()).toBeVisible();
  const n = await cards.count();
  expect(n).toBeGreaterThan(1);
  for (let i = 0; i < n; i++) {
    const [title, test] = await Promise.all([
      cards.nth(i).getByRole("heading").first().boundingBox(),
      cards
        .nth(i)
        .getByRole("button", { name: /^Test / })
        .boundingBox(),
    ]);
    expect(Math.abs(title!.y - test!.y), `card ${i}`).toBeLessThan(24);
  }
});

test("a worded ghost button is in the accent colour, the shell's own are not", async ({ page }) => {
  await open(page, "/indexers");
  const forget = page.getByRole("button", { name: /^Forget the learned limit/ }).first();
  await expect(forget).toBeVisible();
  const colours = await Promise.all(
    [forget, page.getByRole("button", { name: "Sign out" }), page.locator("body")].map((l) =>
      l.evaluate((el) => getComputedStyle(el).color),
    ),
  );
  expect(colours[0]).not.toEqual(colours[2]);
  expect(colours[1]).toEqual(colours[2]);
});

test("instance: recent hunts start their text at one edge", async ({ page }) => {
  await open(page, "/instances/1");
  const texts = page.locator("[class*=recentText]");
  await expect(texts.first()).toBeVisible();
  const lefts = await texts.evaluateAll((els) => els.map((e) => e.getBoundingClientRect().left));
  expect(lefts.length).toBeGreaterThan(1);
  expect(spread(lefts)).toBeLessThanOrEqual(1);
});

test("a table's row heading is set like its cells", async ({ page }) => {
  await open(page, "/indexers/stats");
  const th = page.locator("tbody th[scope=row]").first();
  await expect(th).toBeVisible();
  const [a, b] = await th.evaluate((el) => {
    const td = el.parentElement!.querySelector("td")!;
    return [el, td].map((x) => {
      const st = getComputedStyle(x);
      return `${st.fontSize} ${st.letterSpacing}`;
    });
  });
  expect(a).toEqual(b);
});

test("a checkbox's explanation starts under its label", async ({ page }) => {
  await open(page, "/targets/new");
  const box = page.getByRole("checkbox", { name: "Meet the profile's cutoff score" });
  await expect(box).toBeVisible();
  const m = await box.evaluate((input) => {
    const label = input.parentElement!;
    const hint = label.nextElementSibling!;
    const pad = parseFloat(getComputedStyle(hint).paddingLeft);
    const next = label.parentElement!.nextElementSibling!;
    return {
      text: label.querySelector("span")!.getBoundingClientRect().left,
      hint: hint.getBoundingClientRect().left + pad,
      gap: next.getBoundingClientRect().top - hint.getBoundingClientRect().bottom,
    };
  });
  expect(Math.abs(m.text - m.hint)).toBeLessThanOrEqual(1);
  expect(m.gap).toBeGreaterThanOrEqual(8);
});

test("discovery: the sources table keeps each time on one line", async ({ page }) => {
  await open(page, "/discovery");
  const cells = page.getByRole("table", { name: "Sources" }).locator("tbody td:nth-child(2)");
  await expect(cells.first()).toBeVisible();
  const heights = await cells.evaluateAll((tds) =>
    tds.map((td) => td.querySelector("time")?.getBoundingClientRect().height ?? 0),
  );
  expect(Math.max(...heights)).toBeLessThan(30);
});

test("findings: a long title takes a second line instead of being cut on the first", async ({
  page,
}) => {
  await open(page, "/findings");
  const link = page.locator("[class*=titleLink]").first();
  await expect(link).toBeVisible();
  expect(await link.evaluate((a) => getComputedStyle(a).whiteSpace)).not.toEqual("nowrap");
});

test("downloads: the queue's columns fit beside the sidebar", async ({ page }) => {
  await open(page, "/downloads");
  const head = page.locator("[class*=qHeadRow]");
  await expect(head).toBeVisible();
  const m = await head.evaluate((row) => {
    const sc = row.parentElement!;
    return { scroll: sc.scrollWidth, client: sc.clientWidth };
  });
  expect(m.scroll).toBeLessThanOrEqual(m.client + 1);
});

test("users: a row has one Manage button, whose menu holds the rest", async ({ page }) => {
  await open(page, "/settings/access");
  const table = page.getByRole("table", { name: "Users" });
  await expect(table).toBeVisible();
  const rows = table.locator("tbody tr");
  const n = await rows.count();
  for (let i = 0; i < n; i++) await expect(rows.nth(i).getByRole("button")).toHaveCount(1);
  await rows
    .first()
    .getByRole("button", { name: /^Manage / })
    .click();
  await expect(page.getByRole("menuitem", { name: "Reset password…" })).toBeVisible();
  // A relative time stays whole in its cell.
  const time = table.locator("tbody time").first();
  expect(await time.evaluate((t) => getComputedStyle(t).whiteSpace)).toEqual("nowrap");
});

test("preflight: the profile check is a card of its own, with a heading", async ({ page }) => {
  await open(page, "/instances/1?tab=preflight");
  const check = page.getByRole("region", { name: "Profile check" });
  await expect(check).toBeVisible();
  await expect(check.getByRole("region", { name: "Language formats" })).toHaveCount(0);
});

test("assignments on a phone: an arrow stands between a rule's tag and its target", async ({
  page,
}) => {
  await open(page, "/instances/1?tab=assignments", phone);
  const tag = page.getByLabel("Tag for rule 1");
  await expect(tag).toBeVisible();
  const m = await tag.evaluate((sel) => {
    const arrow = sel.parentElement!.querySelector("[class*=arrow]")!;
    const target = sel.parentElement!.querySelector("[class*=arrow] ~ select")!;
    return {
      shown: getComputedStyle(arrow).display !== "none",
      between:
        arrow.getBoundingClientRect().top >= sel.getBoundingClientRect().bottom - 1 &&
        arrow.getBoundingClientRect().bottom <= target.getBoundingClientRect().top + 1,
    };
  });
  expect(m).toEqual({ shown: true, between: true });
});

test("system: the background jobs fit their card, Run now included", async ({ page }) => {
  await open(page, "/settings/system");
  const table = page.getByRole("table", { name: "Background jobs" });
  await expect(table).toBeVisible();
  const m = await table.evaluate((t) => {
    const w = t.parentElement!;
    return { scroll: w.scrollWidth, client: w.clientWidth };
  });
  expect(m.scroll).toBeLessThanOrEqual(m.client + 1);
  // A row's one button ends at the table's right edge.
  const gap = await table.evaluate((t) => {
    const b = t.querySelector("tbody td:last-child > button")!;
    const td = b.parentElement!;
    return (
      td.getBoundingClientRect().right -
      parseFloat(getComputedStyle(td).paddingRight) -
      b.getBoundingClientRect().right
    );
  });
  expect(Math.abs(gap)).toBeLessThanOrEqual(1);
});
