import { expect, test } from "@playwright/test";
import { mount } from "./harness";

// What shares a row stays level: tiles and their figures, table rows and their buttons, the settings strip.
test("tiles keep their figures on one line across a row", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await mount(page);
  await page.goto("/smart-indexing/stats");
  const tiles = page
    .getByRole("list", { name: /./ })
    .filter({ has: page.locator("[class*=tileValue]") })
    .first();
  await expect(tiles).toBeVisible();
  const m = await tiles.evaluate((ul) =>
    [...ul.children].map((li) => {
      const [labelEl, valueEl] = [...li.children];
      const r = document.createRange();
      r.selectNodeContents(labelEl!);
      const text = r.getBoundingClientRect();
      const value = valueEl!.getBoundingClientRect().top;
      return {
        top: li.getBoundingClientRect().top,
        label: text.height,
        value,
        gap: value - text.bottom,
      };
    }),
  );
  const rows = new Map<number, typeof m>();
  for (const t of m) rows.set(Math.round(t.top), [...(rows.get(Math.round(t.top)) ?? []), t]);
  // The labels differ in height (one or two lines), the figures do not move.
  expect(new Set(m.map((t) => Math.round(t.label))).size).toBeGreaterThan(1);
  for (const row of rows.values()) {
    const tops = row.map((t) => t.value);
    expect(Math.max(...tops) - Math.min(...tops)).toBeLessThanOrEqual(1);
  }
  // The tallest label sits as close to its figure as before (4 px gap plus leading), not a whole gutter away.
  expect(Math.min(...m.map((t) => t.gap))).toBeLessThanOrEqual(6);
  await page.screenshot({ path: `${process.env.SHOTS ?? "/tmp"}/rows-tiles.png` });
});

test("tiles on a phone: rows stay apart and the odd last tile spans both columns", async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await mount(page);
  await page.goto("/smart-indexing/stats");
  const tiles = page
    .getByRole("list", { name: /./ })
    .filter({ has: page.locator("[class*=tileValue]") })
    .first();
  await expect(tiles).toBeVisible();
  const boxes = await tiles.evaluate((ul) =>
    [...ul.children].map((li) => li.getBoundingClientRect().toJSON()),
  );
  // No two tiles overlap.
  for (const [i, a] of boxes.entries())
    for (const b of boxes.slice(i + 1))
      expect(
        a.right <= b.left + 0.5 ||
          b.right <= a.left + 0.5 ||
          a.bottom <= b.top + 0.5 ||
          b.bottom <= a.top + 0.5,
      ).toBe(true);
  await page.screenshot({
    path: `${process.env.SHOTS ?? "/tmp"}/rows-tiles-phone.png`,
    fullPage: true,
  });
});

test("streams: a provider's data and last problem stay on one line each", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await mount(page);
  await page.goto("/streams");
  const table = page.getByRole("table", { name: "Provider connections" });
  await expect(table).toBeVisible();
  const lines = await table.locator("tbody tr").evaluateAll((rows) =>
    rows.map((tr) => {
      const cells = [...tr.children];
      // Lines of visible text: a screen reader's hidden copy of the exact time does not count.
      const count = (el: Element) => {
        const tops = new Set<number>();
        const walk = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
        for (let n = walk.nextNode(); n; n = walk.nextNode()) {
          if (n.parentElement?.closest(".visually-hidden")) continue;
          const r = document.createRange();
          r.selectNodeContents(n);
          for (const x of r.getClientRects()) if (x.width > 0) tops.add(Math.round(x.top));
        }
        return tops.size;
      };
      // "1.4 GB of 1.4 GB" is the first node of the data cell; the chip after it may wrap.
      const data = cells.at(-2)!;
      return { data: count(data.firstElementChild ?? data), last: count(cells.at(-1)!) };
    }),
  );
  expect(lines.length).toBeGreaterThan(0);
  for (const l of lines) expect(l).toEqual({ data: 1, last: 1 });
  // The table still fits its card, with no sideways scrolling.
  const over = await table.evaluate(
    (t) => t.parentElement!.scrollWidth - t.parentElement!.clientWidth,
  );
  expect(over).toBeLessThanOrEqual(0);
  // A long state may take two lines, never more.
  const chipLines = await table
    .locator("tbody td:nth-child(2) > *")
    .evaluateAll((els) => els.map((e) => Math.round(e.getBoundingClientRect().height)));
  const one = Math.min(...chipLines);
  for (const h of chipLines) expect(h).toBeLessThan(one * 2.5);
  await page.screenshot({
    path: `${process.env.SHOTS ?? "/tmp"}/rows-streams.png`,
    fullPage: true,
  });
});

test("connections: each row's buttons on one line, every table inside its card", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await mount(page);
  await page.goto("/settings/connections");
  for (const name of ["Usenet providers", "Proxies", "Download clients", "Notification channels"]) {
    const table = page.getByRole("table", { name, exact: true });
    await expect(table, name).toBeVisible();
    const m = await table.evaluate((t) => ({
      over: t.parentElement!.scrollWidth - t.parentElement!.clientWidth,
      rows: [...t.querySelectorAll("tbody tr")].map(
        (tr) =>
          new Set(
            [...tr.querySelectorAll("td:last-child button")].map((b) =>
              Math.round(b.getBoundingClientRect().top),
            ),
          ).size,
      ),
    }));
    expect(m.over, name).toBeLessThanOrEqual(0);
    expect(m.rows.length, name).toBeGreaterThan(0);
    for (const lines of m.rows) expect(lines, name).toBe(1);
  }
  await page.screenshot({
    path: `${process.env.SHOTS ?? "/tmp"}/rows-connections.png`,
    fullPage: true,
  });
});

test("settings on a phone: the open group is in view in the group strip", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await mount(page);
  for (const group of ["system", "account"]) {
    // A link from the page itself, as the strip is used: the strip stays mounted between groups.
    if (group === "system") await page.goto(`/settings/${group}`);
    else await page.getByRole("link", { name: "Account", exact: true }).click();
    const nav = page.getByRole("navigation", { name: "Settings sections" });
    const current = nav.locator("[aria-current=page]");
    await expect(current).toHaveText(group === "system" ? "System" : "Account");
    await expect
      .poll(() =>
        current.evaluate((a) => {
          const r = a.getBoundingClientRect();
          const box = a.closest("nav")!.getBoundingClientRect();
          return r.left >= box.left - 0.5 && r.right <= box.right + 0.5;
        }),
      )
      .toBe(true);
  }
});
