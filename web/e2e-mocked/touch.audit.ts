import { expect, test } from "@playwright/test";
import { mount, overflow, setTheme } from "./harness";

// A phone's fingers: on a touch screen every control of every page is at least 40px high (44px
// for the full-size ones), a tick box at least 22px, and the page links sit in a bar at the
// bottom of the screen that nothing of the page hides behind.
const ROUTES = [
  "/",
  "/library",
  "/library/1",
  "/nzb-library",
  "/findings",
  "/findings?item=1",
  "/activity",
  "/history",
  "/downloads",
  "/downloads/claims",
  "/streams",
  "/logs",
  "/upcoming",
  "/discovery",
  "/indexers",
  "/indexers/sync",
  "/indexers/import",
  "/indexers/clients",
  "/indexers/search",
  "/indexers/requests",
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

/** Controls of the page under the sizes a finger needs, as "tag[label] height". */
const smallControls = () => {
  const out: string[] = [];
  const label = (el: Element) =>
    `${el.tagName.toLowerCase()}[${(el.getAttribute("aria-label") ?? el.textContent ?? el.getAttribute("name") ?? "").trim().slice(0, 30)}]`;
  for (const el of document.querySelectorAll<HTMLElement>(
    "button, select, summary, input:not([type=hidden]), textarea, [role=tab], [role^=menuitem], [role=option]",
  )) {
    const r = el.getBoundingClientRect();
    const cs = getComputedStyle(el);
    if (r.width <= 1 || r.height <= 0 || cs.visibility === "hidden") continue;
    if (el.closest("[hidden], [inert], .visually-hidden")) continue;
    // The player's own skin sizes its buttons for touch itself.
    if (el.closest("media-controller, video-skin, [class*=vjs], [data-player]")) continue;
    const box = el instanceof HTMLInputElement && /^(checkbox|radio)$/.test(el.type);
    const range = el instanceof HTMLInputElement && el.type === "range";
    if (range) continue;
    const need = box ? 22 : 40;
    // A smaller box inside a label of full size is pressed through the label.
    const around = box ? el.closest("label")?.getBoundingClientRect() : undefined;
    if (around && around.height >= 40 && around.width >= 40) continue;
    if (Math.round(r.height) < need) out.push(`${label(el)} ${Math.round(r.height)}px`);
  }
  // A link that stands by itself (a row, a card's action) is a target too; one inside a sentence
  // cannot grow and is left alone.
  for (const el of document.querySelectorAll<HTMLElement>("main a[href]")) {
    const r = el.getBoundingClientRect();
    const cs = getComputedStyle(el);
    if (r.width <= 1 || r.height <= 0 || cs.visibility === "hidden" || cs.display === "inline")
      continue;
    if (el.closest("[hidden], [inert]")) continue;
    if (Math.round(r.height) < 32) out.push(`${label(el)} ${Math.round(r.height)}px`);
  }
  return [...new Set(out)];
};

test.describe("touch", () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 844 } });

  test("every control is large enough for a finger", async ({ page }) => {
    test.setTimeout(300_000);
    await setTheme(page, "light");
    await mount(page, {});
    const out: string[] = [];
    for (const route of ROUTES) {
      await page.goto(route);
      await page.waitForTimeout(1200);
      for (const p of await page.evaluate(smallControls)) out.push(`${route}: ${p}`);
      const o = await overflow(page);
      if (o > 0) out.push(`${route}: page overflow ${o}px`);
    }
    if (out.length) console.log(out.join("\n"));
    expect(out).toEqual([]);
  });

  test("the bottom bar holds the page links and the menu, clear of the page", async ({ page }) => {
    await setTheme(page, "light");
    await mount(page, {});
    await page.goto("/");
    const dock = page.getByRole("navigation", { name: "Quick links" });
    await expect(dock).toBeVisible();
    const box = (await dock.boundingBox())!;
    expect(Math.round(box.y + box.height)).toBe(844);
    for (const name of ["Dashboard", "Library", "Findings", "Downloads"]) {
      const link = dock.getByRole("link", { name: new RegExp(`^${name}`) });
      expect((await link.boundingBox())!.height).toBeGreaterThanOrEqual(44);
    }
    await expect(dock.getByRole("link", { name: /^Dashboard/ })).toHaveAttribute(
      "aria-current",
      "page",
    );
    // The page's last element ends above the bar once scrolled to the end.
    await page.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight));
    const lastBottom = await page.evaluate(() => {
      const main = document.getElementById("main")!;
      return (main.lastElementChild as HTMLElement).getBoundingClientRect().bottom;
    });
    expect(lastBottom).toBeLessThanOrEqual(box.y);
    // A link leads to its page; the menu button opens the drawer with every other page.
    await dock.getByRole("link", { name: /^Library/ }).click();
    await expect(page.getByRole("heading", { level: 1, name: "Library" })).toBeVisible();
    await dock.getByRole("button", { name: /Open menu/ }).click();
    const drawer = page.getByRole("dialog");
    await expect(drawer.getByRole("link", { name: "Manual search" })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(drawer).toHaveCount(0);
  });

  test("a save bar rests at the form's end until there is something to save", async ({ page }) => {
    await setTheme(page, "light");
    await mount(page, {});
    await page.goto("/targets/1");
    const save = page.getByRole("button", { name: /^Save/ }).first();
    await expect(page.getByLabel("Name", { exact: true })).toBeVisible();
    // Unchanged: the bar is below the screen, with the rest of the form's end.
    await expect(save).not.toBeInViewport();
    await page.getByLabel("Name", { exact: true }).fill("Another name");
    await expect(save).toBeInViewport();
    const dock = (await page.getByRole("navigation", { name: "Quick links" }).boundingBox())!;
    const b = (await save.boundingBox())!;
    expect(b.y + b.height).toBeLessThanOrEqual(dock.y);
  });
});

test.describe("phone cards", () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 844 } });

  test("a card's figures stand two to a row, and nothing after them is pushed in", async ({
    page,
  }) => {
    await mount(page, {});
    for (const route of ["/indexers/stats", "/history", "/smart-indexing/stats"]) {
      await page.goto(route);
      await expect(page.locator("td[class*=num][data-label]").first()).toBeVisible();
      const found = await page.evaluate(() => {
        // CSS Modules name the class "_num_<hash>".
        const isNum = (el: Element) => /(^|[\s_])num(_|\s|$)/.test(el.className);
        let pairs = 0;
        const pushed: string[] = [];
        for (const row of document.querySelectorAll("table tbody tr")) {
          const nums = [...row.querySelectorAll<HTMLElement>("td[data-label]")].filter(
            (c) => isNum(c) && c.getBoundingClientRect().height > 0,
          );
          for (let i = 1; i < nums.length; i++) {
            const a = nums[i - 1]!.getBoundingClientRect();
            const b = nums[i]!.getBoundingClientRect();
            if (Math.abs(a.top - b.top) < 1 && b.left > a.left + 50) pairs++;
          }
          // A cell after a figure starts at the card's edge, as the cells before it do.
          const left = row.getBoundingClientRect().left;
          for (const cell of row.querySelectorAll<HTMLElement>("td")) {
            const r = cell.getBoundingClientRect();
            const prev = cell.previousElementSibling;
            if (!r.height || !prev || !isNum(prev) || isNum(cell)) continue;
            const text = parseFloat(getComputedStyle(cell).paddingLeft);
            const labelled = cell.hasAttribute("data-label") && !/cellLong/.test(cell.className);
            if (r.left - left > 1 || (!labelled && text > 1))
              pushed.push((cell.textContent ?? "").trim().slice(0, 30));
          }
        }
        return { pairs, pushed };
      });
      expect(found.pairs, route).toBeGreaterThan(0);
      expect(found.pushed, route).toEqual([]);
    }
  });

  test("a recent hunt's text runs the card's width, after its outcome", async ({ page }) => {
    await mount(page, {});
    await page.goto("/instances/1");
    const item = page.locator("li:has([class*=recentText])").first();
    await expect(item).toBeVisible();
    const share = await item.evaluate((li) => {
      const text = li.querySelector("[class*=recentText]")!;
      const widest = Math.max(...[...text.getClientRects()].map((r) => r.width));
      return widest / li.getBoundingClientRect().width;
    });
    expect(share).toBeGreaterThan(0.85);
  });

  test("a card keeps more of the screen for what it holds", async ({ page }) => {
    await mount(page, {});
    await page.goto("/indexers/stats");
    const card = page.locator("main [class*=card]").filter({ hasText: "By indexer" }).first();
    await expect(card).toBeVisible();
    const inner = await card.evaluate((c) => {
      const cs = getComputedStyle(c);
      return c.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight);
    });
    // 390 px less the page's and the card's side padding and the card's border.
    expect(inner).toBeGreaterThanOrEqual(330);
  });
});

test("a wide screen has no bottom bar", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await mount(page, {});
  await page.goto("/");
  await expect(page.getByRole("heading", { level: 1, name: "Dashboard" })).toBeVisible();
  await expect(page.getByRole("navigation", { name: "Quick links" })).toHaveCount(0);
});
