// Routes the other audits leave out (the add page, a new target, a missing library title, an unknown
// address, a saved-NZB watch page, one *arr request): no layout problem or console error at a
// desktop, a phone and a 320 px screen.
import { expect, test } from "@playwright/test";
import { layoutProblems, mount } from "./harness";
const routes = [
  "/add",
  "/targets/new",
  "/library/99999",
  "/nope",
  "/watch/library/1",
  "/indexers/requests/arr/1",
];
for (const [name, vp, phone] of [
  ["desktop", { width: 1280, height: 800 }, false],
  ["phone", { width: 390, height: 844 }, true],
  ["small", { width: 320, height: 640 }, true],
] as const) {
  test(`extra ${name}`, async ({ browser }) => {
    const ctx = await browser.newContext({
      viewport: vp,
      hasTouch: phone,
      isMobile: phone,
      baseURL: "http://app.test",
    });
    const page = await ctx.newPage();
    const mock = await mount(page);
    const out: string[] = [];
    for (const r of routes) {
      await page.goto(r);
      await page.waitForTimeout(700);
      for (const p of await layoutProblems(page, phone)) out.push(`${r}: ${p}`);
    }
    out.push(...mock.problems);
    expect(out).toEqual([]);
    await ctx.close();
  });
}
