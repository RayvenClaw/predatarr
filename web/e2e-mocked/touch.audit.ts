import { expect, test } from "@playwright/test";
import { layoutProblems, mount, overflow, setTheme } from "./harness";

// A phone's fingers: on a touch screen every control of every page is at least 40px high (44px
// for the full-size ones), a tick box at least 22px, and the page links sit in a bar at the
// bottom of the screen that nothing of the page hides behind.
const ROUTES = [
  "/",
  "/library",
  "/library/1",
  "/nzb-library",
  "/moments",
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

  test("what a button opens is large enough too: menus, dialogs, drawers", async ({ page }) => {
    test.setTimeout(600_000);
    await setTheme(page, "light");
    await mount(page, {});
    const out: string[] = [];
    let opened = 0;
    const layers = page.locator("dialog[open], [role=dialog], [role=alertdialog], [role=menu]");
    for (const route of ROUTES) {
      await page.goto(route);
      await page.waitForTimeout(1000);
      // Buttons that say they open something, and those named like it ("Add…", "+ New", "Edit").
      const openers = page.locator(
        "main button[aria-haspopup], header button, nav[aria-label='Quick links'] button",
      );
      const named = page
        .locator("main button:not([aria-haspopup])")
        .filter({ hasText: /^(\+|Add|New|Edit|Create|Change|Rename|More filters|Move|Send)|…$/ });
      for (const group of [openers, named]) {
        const n = Math.min(await group.count(), 12);
        for (let i = 0; i < n; i++) {
          const b = group.nth(i);
          if (!(await b.isVisible().catch(() => false)) || !(await b.isEnabled())) continue;
          const name = ((await b.getAttribute("aria-label")) ?? (await b.innerText())).slice(0, 30);
          const before = await layers.count();
          await b.click({ timeout: 2000 }).catch(() => {});
          await page.waitForTimeout(250);
          if ((await layers.count()) > before) {
            opened++;
            for (const p of await page.evaluate(smallControls))
              out.push(`${route} > ${name}: ${p}`);
            // Nothing a layer holds lies past the screen's edge.
            const wide = await layers.last().evaluate((el) => {
              const r = el.getBoundingClientRect();
              return r.right > innerWidth + 1 || r.left < -1 || r.bottom > innerHeight + 1;
            });
            if (wide) out.push(`${route} > ${name}: opens past the screen's edge`);
            if (process.env.OPENED)
              await page.screenshot({
                path: `${process.env.SHOTS}/open-${route.replace(/[^a-z0-9]+/gi, "_")}-${i}-${name.replace(/[^a-z0-9]+/gi, "_")}.png`,
              });
          }
          // Back to the page as it was: a click may have navigated or changed it.
          await page.goto(route);
          await page.waitForTimeout(400);
        }
      }
    }
    const unique = [...new Set(out.map((l) => l.replace(/^[^>]*> [^:]*: /, "")))];
    if (out.length) console.log(out.join("\n"));
    expect(unique).toEqual([]);
    expect(opened).toBeGreaterThan(40);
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
    // The drawer folds each task: open Indexing to reach its pages.
    await drawer.getByRole("button", { name: "Indexing" }).click();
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

test.describe("small phone", () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 320, height: 568 } });

  test("every page fits a 320 px screen with its larger controls", async ({ page }) => {
    test.setTimeout(300_000);
    await mount(page, {});
    const out: string[] = [];
    for (const route of ROUTES) {
      await page.goto(route);
      await page.waitForTimeout(1000);
      const o = await overflow(page);
      if (o > 0) out.push(`${route}: page overflow ${o}px`);
      for (const p of await layoutProblems(page, true))
        if (/^(off-screen|clipped)/.test(p)) out.push(`${route}: ${p}`);
    }
    if (out.length) console.log(out.join("\n"));
    expect(out).toEqual([]);
  });

  test("signing in: fields and button are finger-sized and fit", async ({ page }) => {
    await mount(page, { "GET /auth/me": { __status: 401 } });
    await page.goto("/");
    await expect(page.getByRole("button", { name: /^Sign in$/ })).toBeVisible();
    expect(await page.evaluate(smallControls)).toEqual([]);
    expect(await overflow(page)).toBe(0);
  });
});

test.describe("phone pages", () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 844 } });

  test("findings: the filter buttons share one row, and a menu opens whole from it", async ({
    page,
  }) => {
    await mount(page, {});
    await page.goto("/findings");
    const names = [/^Status/, /^Problem/, /^Hunt state/, /^Instance/, /^More filters/];
    const tops: number[] = [];
    for (const name of names) {
      const b = page.getByRole("toolbar", { name: "Filters" }).getByRole("button", { name });
      await expect(b).toBeAttached();
      tops.push(Math.round(await b.evaluate((el) => el.getBoundingClientRect().top)));
    }
    expect(new Set(tops).size).toBe(1);
    expect(await overflow(page)).toBe(0);
    // The last button is reached by swiping the row; its menu is not cut by the row it opens from.
    const last = page.getByRole("button", { name: /^Instance/ });
    await last.scrollIntoViewIfNeeded();
    await last.click();
    const item = page.getByRole("menuitemradio").last();
    await expect(item).toBeVisible();
    const hit = await item.evaluate((el) => {
      const r = el.getBoundingClientRect();
      return el.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2));
    });
    expect(hit).toBe(true);
  });

  test("a long dialog keeps its buttons in reach, at its lower edge", async ({ page }) => {
    await mount(page, {});
    await page.goto("/indexers");
    await page
      .getByRole("button", { name: /Add indexer/ })
      .first()
      .click();
    const dialog = page.getByRole("dialog");
    const save = dialog.getByRole("button", { name: "Save" });
    // The form is longer than the screen, and Save shows without scrolling to its end.
    expect(await dialog.evaluate((d) => d.scrollHeight > d.clientHeight + 100)).toBe(true);
    await expect(save).toBeInViewport({ ratio: 1 });
    const gap = async () =>
      Math.round(
        (await dialog.evaluate((d) => d.getBoundingClientRect().bottom)) -
          (await save.evaluate((b) => b.getBoundingClientRect().bottom)),
      );
    const before = await gap();
    await dialog.evaluate((d) => d.scrollTo(0, d.scrollHeight));
    // Scrolled to the end the row stands where it stood: flush with the dialog, no jump.
    expect(await gap()).toBe(before);
    expect(before).toBeLessThanOrEqual(20);
  });

  test("watch: what is known about the stream starts folded", async ({ page }) => {
    await mount(page, {});
    await page.goto("/watch/abc");
    const about = page.locator("details", { hasText: "About this stream" });
    await expect(about).toBeVisible();
    expect(await about.evaluate((d) => (d as HTMLDetailsElement).open)).toBe(false);
  });
});

test.describe("phone cards", () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 844 } });

  test("a card's figures stand two to a row, and nothing after them is pushed in", async ({
    page,
  }) => {
    await mount(page, {});
    for (const route of ["/indexers/stats", "/history", "/smart-indexing/stats", "/streams"]) {
      await page.goto(route);
      await expect(page.locator("td[class*=num][data-label]").first()).toBeVisible();
      const found = await page.evaluate(() => {
        // CSS Modules name the class "_num_<hash>".
        const isNum = (el: Element) => /(^|[\s_])num(_|\s|$)/.test(el.className);
        let pairs = 0;
        let ragged = 0;
        let lone = 0;
        const pushed: string[] = [];
        for (const row of document.querySelectorAll("table tbody tr")) {
          const nums = [...row.querySelectorAll<HTMLElement>("td[data-label]")].filter(
            (c) => isNum(c) && c.getBoundingClientRect().height > 0,
          );
          for (let i = 1; i < nums.length; i++) {
            const a = nums[i - 1]!.getBoundingClientRect();
            const b = nums[i]!.getBoundingClientRect();
            if (Math.abs(a.top - b.top) < 1 && b.left > a.left + 50) {
              pairs++;
              // The second figure starts where the values of the label-and-value rows start.
              const plain = [...row.querySelectorAll<HTMLElement>("td[data-label]")].find(
                (c) => !isNum(c) && !/cellLong/.test(c.className) && c.offsetHeight > 0,
              );
              const value =
                plain &&
                plain.getBoundingClientRect().left +
                  parseFloat(getComputedStyle(plain).paddingLeft);
              if (value !== undefined && Math.abs(b.left - value) > 2) ragged++;
            }
          }
          // A figure with no figure beside it is a row of label and value, not half a pair.
          if (nums.length === 1 && getComputedStyle(nums[0]!).display === "inline-block") lone++;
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
        return { pairs, pushed, ragged, lone };
      });
      expect(found.pairs, route).toBeGreaterThan(0);
      expect(found.pushed, route).toEqual([]);
      expect([found.ragged, found.lone], route).toEqual([0, 0]);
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
  // And it has room for what a phone folds or lines up in one row.
  await page.goto("/watch/abc");
  const about = page.locator("details", { hasText: "About this stream" });
  await expect(about).toBeVisible();
  expect(await about.evaluate((d) => (d as HTMLDetailsElement).open)).toBe(true);
});
