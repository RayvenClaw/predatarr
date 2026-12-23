import { test } from "@playwright/test";
import { layoutProblems, mount, overflow, sizes, setTheme } from "./harness";

// Every screen renders from synthesized answers without console errors or sideways overflow.
const routes = [
  "/",
  "/findings",
  "/targets",
  "/targets/new",
  "/instances",
  "/instances/1",
  "/indexers",
  "/indexers/sync",
  "/indexers/import",
  "/indexers/cache",
  "/indexers/filter",
  "/indexers/clients",
  "/titles",
  "/activity",
  "/history",
  "/downloads",
  "/downloads/claims",
  "/logs",
  "/logs?source=stored",
  "/streams",
  "/upcoming",
  "/discovery",
  "/library",
  "/nzb-library",
  "/indexers/search",
  "/settings/account",
  "/settings/connections",
  "/settings/access",
  "/settings/data",
  "/settings/system",
];
for (const [name, vp] of sizes)
  for (const theme of ["light", "dark"] as const)
    test.describe(`smoke ${name} ${theme}`, () => {
      if (name === "phone") test.use({ hasTouch: true, isMobile: true, viewport: vp });
      test(`routes`, async ({ page }) => {
        test.setTimeout(300_000);
        await page.setViewportSize(vp);
        await setTheme(page, theme);
        const m = await mount(page);
        const out: string[] = [];
        for (const r of routes) {
          m.problems.length = 0;
          await page.goto(r);
          // The watch page asks for its stream's state for ever, so the wait has an end.
          await page.waitForLoadState("networkidle", { timeout: 5000 }).catch(() => {});
          await page.waitForTimeout(300);
          const o = await overflow(page);
          if (o > 0) out.push(`${r}: overflow ${o}`);
          for (const p of await layoutProblems(page, name === "phone")) out.push(`${r}: ${p}`);
          for (const p of m.problems) out.push(`${r}: ${p}`);
          await page.screenshot({
            path: `${process.env.SHOTS}/${name}-${theme}${r.replace(/[^a-z0-9]+/gi, "_")}.png`,
            fullPage: true,
          });
        }
        if (out.length) console.log(out.join("\n"));
        if (out.length) throw new Error(`${out.length} problems`);
      });
    });
