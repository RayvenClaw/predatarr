// What has to fit between the two or three widths the other audits look at: an upright tablet, half a
// screen, a small and a scaled laptop, a wide screen. And what plausible data hides: times at their
// longest ("59 minutes ago"), one of everything, log lines of several rows.
import { expect, test, type Page } from "@playwright/test";
import { mount } from "./harness";
import { ROUTES } from "./routes";
import { countsAre, fake, NOW } from "./synth";

const WIDTHS = [320, 768, 900, 1024, 1180, 1280, 1536, 1920, 2560];

/** The mocked times end an hour before `NOW`: a minute earlier, the newest reads "59 minutes ago". */
const atTheLongest = (page: Page) => page.clock.setFixedTime(new Date((NOW - 60) * 1000));

/** What does not fit on the page as it stands. `tablesFit`: no table may have to scroll. */
const misfits = (page: Page, tablesFit: boolean) =>
  page.evaluate((tablesFit) => {
    const out = new Set<string>();
    const seen = (el: Element) => {
      const r = el.getBoundingClientRect();
      const cs = getComputedStyle(el);
      return r.width > 1 && r.height > 1 && cs.visibility !== "hidden" && cs.display !== "none";
    };
    const words = (el: Element) => (el.textContent ?? "").trim().replace(/\s+/g, " ").slice(0, 40);
    const root = document.documentElement;
    if (root.scrollWidth > root.clientWidth)
      out.add(`the page is ${root.scrollWidth - root.clientWidth}px wider than its window`);

    // Fields side by side: a label on two lines put its field below the one beside it.
    for (const parent of document.querySelectorAll("main *")) {
      const fields = [...parent.children].filter((k) => k.matches("[class*=field]") && seen(k));
      for (let i = 1; i < fields.length; i++) {
        const [a, b] = [fields[i - 1]!, fields[i]!];
        if (Math.abs(a.getBoundingClientRect().top - b.getBoundingClientRect().top) > 1) continue;
        const [x, y] = [a, b].map((f) =>
          [...f.querySelectorAll("input:not([type=checkbox], [type=radio]), select")].find(seen),
        );
        if (!x || !y) continue;
        if (Math.abs(x.getBoundingClientRect().top - y.getBoundingClientRect().top) > 1.5)
          out.add(`not level: "${words(a)}" and "${words(b)}"`);
      }
    }

    // A choice that shows only part of itself.
    const ink = document.createElement("canvas").getContext("2d")!;
    for (const list of document.querySelectorAll<HTMLSelectElement>("main select")) {
      if (!seen(list)) continue;
      const cs = getComputedStyle(list);
      ink.font = `${cs.fontWeight} ${cs.fontSize} ${cs.fontFamily}`;
      const chosen = list.selectedOptions[0]?.textContent ?? "";
      const room = list.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight);
      if (ink.measureText(chosen).width > room + 1) out.add(`cut choice: "${chosen}"`);
    }

    /** The left and right edge of the words in `el`, or of a chip or control among them. */
    const edges = (el: Element) => {
      let [left, right] = [Infinity, -Infinity];
      const take = (r: DOMRect) => {
        left = Math.min(left, r.left);
        right = Math.max(right, r.right);
      };
      const walk = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
      while (walk.nextNode()) {
        const n = walk.currentNode;
        const at = n.parentElement!;
        if (!n.textContent?.trim() || !seen(at) || at.closest(".visually-hidden")) continue;
        const range = document.createRange();
        range.selectNodeContents(n);
        for (const r of range.getClientRects()) take(r);
      }
      for (const box of el.querySelectorAll("[class*=chip], [class*=lang], button, select, input"))
        if (seen(box)) take(box.getBoundingClientRect());
      return right < 0 ? null : { left, right };
    };
    for (const t of document.querySelectorAll<HTMLElement>("main :is(table, [role=grid])")) {
      const box = t.matches("table") ? t.parentElement! : t;
      if (!seen(t)) continue;
      const name = t.getAttribute("aria-label") ?? words(t);
      if (tablesFit && box.scrollWidth > box.clientWidth + 1)
        out.add(`${name}: ${box.scrollWidth - box.clientWidth}px out of view`);
      // A heading over its column: one edge of its words in line with the first values under it.
      if (!(t instanceof HTMLTableElement)) continue;
      const heads = [...(t.tHead?.rows[0]?.cells ?? [])];
      if (!heads[0] || getComputedStyle(t.tHead!).position === "absolute") continue;
      const row = t.tBodies[0]?.rows[0];
      if (row?.cells.length !== heads.length) continue;
      heads.forEach((h, i) => {
        const [a, b] = [edges(h), edges(row.cells[i]!)];
        if (a && b && Math.abs(a.left - b.left) > 2.5 && Math.abs(a.right - b.right) > 2.5)
          out.add(`${name}: "${words(h)}" does not stand over its column`);
      });
    }

    // Words broken in two though there was a space near. A text with a long unbroken word may.
    const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    while (walk.nextNode()) {
      const n = walk.currentNode as Text;
      const at = n.parentElement!;
      if (/\S{19}/.test(n.data) || at.closest("script, style, option, .visually-hidden, code"))
        continue;
      for (const m of n.data.matchAll(/(?<![_\p{L}])[\p{L}\p{N}’']{2,}(?![_\p{L}])/gu)) {
        const range = document.createRange();
        range.setStart(n, m.index);
        range.setEnd(n, m.index + m[0].length);
        const tops = [...range.getClientRects()].filter((r) => r.width > 0.5).map((r) => r.top);
        if (tops.length > 1 && Math.max(...tops) - Math.min(...tops) > 4)
          out.add(`broken word: "${m[0]}" in "${words(at)}"`);
      }
    }
    return [...out];
  }, tablesFit);

for (const route of ROUTES)
  test(`${route} fits at every width`, async ({ page }) => {
    await atTheLongest(page);
    await page.setViewportSize({ width: 1280, height: 900 });
    await mount(page);
    await page.goto(route);
    await page.waitForTimeout(1200);
    // What a folded section holds is part of the page.
    await page.evaluate(() => {
      for (const d of document.querySelectorAll<HTMLDetailsElement>("main details")) d.open = true;
    });
    const found: string[] = [];
    for (const width of WIDTHS) {
      await page.setViewportSize({ width, height: 900 });
      await page.waitForTimeout(150);
      // Between a tablet's cards and a laptop, a table of ten columns scrolls in its own box.
      const tablesFit = width < 1024 || width >= 1280;
      for (const m of await misfits(page, tablesFit)) found.push(`${width}: ${m}`);
    }
    expect(found).toEqual([]);
  });

test.describe("one of everything", () => {
  test.beforeAll(() => countsAre(1));
  test.afterAll(() => countsAre(null));

  test("the words beside a 1 are singular", async ({ page }) => {
    test.setTimeout(240_000);
    await atTheLongest(page);
    await page.setViewportSize({ width: 1280, height: 900 });
    await mount(page);
    const found: string[] = [];
    for (const route of ROUTES) {
      await page.goto(route);
      await page.waitForTimeout(900);
      const text = await page.evaluate(() => {
        for (const d of document.querySelectorAll<HTMLDetailsElement>("main details"))
          d.open = true;
        return document.querySelector("main")?.innerText ?? "";
      });
      // "1 of 1 downloads" counts out of something, "1 ms" is a unit, and the mock numbers its words
      // ("alternatives 1 passes", "rejections 1"). No page offers a range of one day.
      for (const m of text.matchAll(
        /(?<!of |last |[Aa]lternatives? )\b1 (?!is\b|was\b|has\b|ms\b|series\b|rejections\b)[a-z]+s\b/g,
      ))
        found.push(`${route}: "${text.slice(Math.max(0, m.index - 20), m.index + 30)}"`);
    }
    expect(found).toEqual([]);
  });
});

for (const [name, viewport] of [
  ["phone", { width: 390, height: 844 }],
  ["desktop", { width: 1280, height: 900 }],
] as const)
  test(`logs on a ${name}: lines of several rows stay in view as they come`, async ({ page }) => {
    await page.setViewportSize(viewport);
    const line = (seq: number) => ({
      seq,
      ts: NOW * 1000 + seq,
      level: "info",
      target: "predatarr::http::access",
      message: `request ${seq}`,
      fields: {
        path: `/api/v1/${"part/".repeat(40)}`,
        statement: "SELECT one, two, three ".repeat(9),
      },
    });
    let last = 400;
    await mount(page, {
      "GET /logs": ({ url }) => {
        const after = Number(url.searchParams.get("after") ?? 0);
        return Array.from({ length: last }, (_, i) => line(i + 1)).filter((l) => l.seq > after);
      },
    });
    await page.goto("/logs");
    const list = page.getByRole("log", { name: "Log lines" });
    // On a phone the log is a screen of its own under the filters.
    await list.scrollIntoViewIfNeeded();
    await list.evaluate((l) => l.scrollIntoView({ block: "end" }));
    const short = () =>
      list.evaluate((l) => Math.round(l.scrollHeight - l.scrollTop - l.clientHeight));
    await expect(list.getByText("request 400", { exact: true })).toBeInViewport();
    expect(await short()).toBeLessThanOrEqual(1);
    await expect(page.getByRole("button", { name: "Pause auto-scroll" })).toBeVisible();
    // The next refresh brings more; without a live stream the page asks every five seconds.
    last = 403;
    await expect(list.getByText("request 403", { exact: true })).toBeInViewport({
      timeout: 15_000,
    });
    expect(await short()).toBeLessThanOrEqual(1);

    // A reader who scrolls up is let go, however the lines above grow on the way.
    await list.hover();
    await page.mouse.wheel(0, -900);
    await expect(page.getByRole("button", { name: /^Resume auto-scroll/ })).toBeVisible();
    const at = await short();
    expect(at).toBeGreaterThan(300);
    await page.waitForTimeout(600);
    expect(await short()).toBe(at);
  });

test("what uses the space: a row ends on one line, whatever its columns hold", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  const storage = fake<{ parts: { limit: string; when_full: string }[] }>("GET", "/system/storage");
  // A setting's name no line can break, and more to say in the last column than in the first.
  storage.parts.forEach((p, i) => {
    p.limit = i ? "No limit of its own." : "Keeps the newest few (PREDATARR_MIGRATION_SNAPSHOTS).";
    p.when_full = "Nothing is deleted by size. A title leaves it when it leaves your *arr. ".repeat(
      2,
    );
  });
  await mount(page, { "GET /system/storage": storage });
  await page.goto("/settings/data");
  const rows = page.getByRole("table", { name: "What uses the space" }).locator("tbody tr");
  await expect(rows.first()).toBeVisible();
  const spread = await rows.evaluateAll((trs) =>
    trs.map((tr) => {
      const ends = [...tr.children].map((c) => c.getBoundingClientRect().bottom);
      return Math.max(...ends) - Math.min(...ends);
    }),
  );
  expect(Math.max(...spread)).toBeLessThanOrEqual(1);
  // And the last column has its share of the width: it was left a word or two to a line.
  const last = await rows.first().locator("td").last().boundingBox();
  expect(last!.width).toBeGreaterThan(150);
});

// A release's name is one long word. Its column has to give way, or the one that says why goes out of
// view. The walk above never meets this table: its request is one for capabilities, which lists none.
test("a search's releases: long names leave the column that says why in view", async ({ page }) => {
  const title =
    "The.Painted.Valley.2011.German.DL.2160p.UHD.BluRay.x265.10bit.HDR.DTS-HD.MA.5.1-PAPERBOAT";
  const rule = "quality_not_allowed";
  const request = fake<{ kind: string; releases: object[] }>("GET", "/indexers/requests/arr/1");
  request.kind = "search";
  request.releases = request.releases.map((r) => ({ ...r, title, sent_title: title, rule }));
  await mount(page, { "GET /indexers/requests/arr/{id}": request });
  await page.goto("/indexers/requests/arr/1");
  const table = page.getByRole("table", { name: "Releases" });
  await expect(table).toBeVisible();
  const hidden: Record<number, number> = {};
  for (const width of [1180, 1280, 1440, 1920]) {
    await page.setViewportSize({ width, height: 900 });
    hidden[width] = await table.evaluate((t) => {
      const box = t.parentElement!;
      return box.scrollWidth - box.clientWidth;
    });
  }
  expect(hidden).toEqual({ 1180: 0, 1280: 0, 1440: 0, 1920: 0 });
});

test("a dialog's fields stand apart", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await mount(page);
  await page.goto("/findings");
  await page.getByRole("button", { name: "Views" }).click();
  await page.getByRole("menuitem", { name: "Save this view…" }).click();
  const dialog = page.getByRole("dialog", { name: "Save this view" });
  // It opens on its first field.
  await expect(dialog.getByLabel("Name")).toBeFocused();
  const gaps = await dialog.locator("form").evaluate((form) => {
    const boxes = [...form.children].map((c) => c.getBoundingClientRect());
    return boxes.slice(1).map((b, i) => b.top - boxes[i]!.bottom);
  });
  expect(gaps.length).toBeGreaterThan(1);
  expect(Math.min(...gaps)).toBeGreaterThanOrEqual(12);
});

test("a contrast theme marks the chosen tab and no other", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.emulateMedia({ forcedColors: "active" });
  await mount(page);
  for (const [route, tabs] of [
    ["/instances/1", page.getByRole("tab")],
    ["/findings", page.getByRole("group", { name: "Quick views" }).getByRole("button")],
  ] as const) {
    await page.goto(route);
    await expect(tabs.first()).toBeVisible();
    const marked = await tabs.evaluateAll((all) =>
      all.map((t) => getComputedStyle(t).outlineStyle === "solid"),
    );
    expect(marked.filter(Boolean)).toHaveLength(1);
  }
});
