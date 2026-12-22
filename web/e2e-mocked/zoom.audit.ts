import { expect, test, type Page } from "@playwright/test";
import { mount } from "./harness";
import { hardStrings } from "./synth";
import { ROUTES } from "./routes";

/** How far the page is wider than the phone, and what sticks out (outside any box that scrolls or clips). */
const wide = (page: Page) =>
  page.evaluate(() => {
    const screen = document.documentElement.clientWidth;
    const by = Math.max(innerWidth, document.documentElement.scrollWidth) - screen;
    if (by <= 0) return null;
    const out: string[] = [];
    for (const el of document.querySelectorAll("body *")) {
      const r = el.getBoundingClientRect();
      if (r.width === 0 || r.right <= screen + 0.5) continue;
      if (el.closest("nav[aria-label='Quick links'], header")) continue; // as wide as the page is
      let p = el.parentElement;
      while (p && p !== document.body && getComputedStyle(p).overflowX === "visible")
        p = p.parentElement;
      if (p && p !== document.body) continue;
      if ([...el.children].some((c) => c.getBoundingClientRect().right >= r.right - 0.5)) continue;
      out.push(
        `${el.tagName.toLowerCase()}.${el.getAttribute("class") ?? ""} "${(el.textContent ?? "").slice(0, 30)}" to ${Math.round(r.right)}`,
      );
    }
    return `${by}px: ${out.slice(0, 5).join(" | ")}`;
  });

for (const hard of [false, true])
  for (const width of [390, 320])
    test.describe(`${hard ? "unbroken names" : "plain names"} at ${width}`, () => {
      test.use({ hasTouch: true, isMobile: true, viewport: { width, height: 700 } });

      test("no page is wider than the phone", async ({ page }) => {
        test.setTimeout(300_000);
        hardStrings(hard);
        await mount(page);
        const out: string[] = [];
        for (const route of ROUTES) {
          await page.goto(route);
          await page.waitForTimeout(900);
          const w = await wide(page);
          if (w) out.push(`${route}: ${w}`);
        }
        expect(out).toEqual([]);
      });
    });

test.describe("opened", () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 360, height: 740 } });

  test("nothing a page unfolds or opens is wider than the phone", async ({ page }) => {
    test.setTimeout(900_000);
    hardStrings(true);
    await mount(page);
    const out = new Set<string>();
    let opened = 0;
    const layers = page.locator("dialog[open], [role=dialog], [role=alertdialog], [role=menu]");
    for (const route of ROUTES) {
      await page.goto(route);
      await page.waitForTimeout(900);
      await page.evaluate(() => {
        for (const d of document.querySelectorAll<HTMLDetailsElement>("main details"))
          d.open = true;
        for (const b of document.querySelectorAll<HTMLElement>(
          "main button[aria-expanded=false]:not([aria-haspopup])",
        ))
          b.click();
      });
      await page.waitForTimeout(500);
      const w = await wide(page);
      if (w) out.add(`${route} unfolded: ${w}`);
      const openers = page
        .locator("main button")
        .and(page.locator("[aria-haspopup]").or(page.getByText(/^(\+|Add|New|Edit|Create)|…$/)));
      await page.goto(route);
      await page.waitForTimeout(500);
      const n = Math.min(await openers.count(), 12);
      for (let i = 0; i < n; i++) {
        const b = openers.nth(i);
        if (!(await b.isVisible().catch(() => false)) || !(await b.isEnabled())) continue;
        const name = ((await b.getAttribute("aria-label")) ?? (await b.innerText())).slice(0, 30);
        await b.click({ timeout: 2000 }).catch(() => {});
        await page.waitForTimeout(250);
        if (await layers.count()) {
          opened++;
          const o = await wide(page);
          if (o) out.add(`${route} > ${name}: ${o}`);
          const inside = await layers.last().evaluate((el) => {
            const past = el.scrollWidth - el.clientWidth;
            if (past <= 0) return null;
            const right = el.getBoundingClientRect().right;
            const who = [...el.querySelectorAll("*")]
              .filter((c) => c.getBoundingClientRect().right > right + 0.5)
              .map((c) => `${c.tagName.toLowerCase()}.${c.getAttribute("class") ?? ""}`);
            return `${past}px inside: ${who.slice(0, 5).join(" | ")}`;
          });
          if (inside) out.add(`${route} > ${name}: ${inside}`);
        }
        await page.goto(route);
        await page.waitForTimeout(350);
      }
    }
    expect([...out]).toEqual([]);
    expect(opened).toBeGreaterThan(30);
  });
});
