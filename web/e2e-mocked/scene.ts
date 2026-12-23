import { expect, test, type Page } from "@playwright/test";
import {
  dialogCycle,
  focusRings,
  layoutProblems,
  mount,
  overflow,
  setTheme,
  sizes,
  type Overrides,
} from "./harness";

/** One state of a screen to check: where it is, what to do there, and which dialog it opens. */
export interface Scene {
  name: string;
  route: string;
  /** Interactions that bring the screen into the state (open a drawer, switch a tab). */
  act?: (page: Page) => Promise<void>;
  /** Opens a dialog or menu; the audit checks it, then closes it with Escape. */
  dialog?: { open: (page: Page) => Promise<void>; name?: string | RegExp };
  /** What must be visible for the screen to count as rendered. */
  expect?: (page: Page) => Promise<void>;
  /** Limits the layout check to this selector (a dialog), default the whole page. */
  within?: string;
  /** Skip the check for sizes where the feature does not exist. */
  only?: "desktop" | "phone";
}

const slug = (s: string) => s.replace(/[^a-z0-9]+/gi, "_");

/**
 * The whole page in one picture. Chromium takes a full-page capture without the phone's touch
 * emulation, so it showed a mouse's control sizes: the window grows to the page's height instead
 * and is captured as it stands, then shrinks back.
 */
async function wholePage(page: Page, path: string) {
  const vp = page.viewportSize()!;
  const height = await page.evaluate(() => document.documentElement.scrollHeight);
  await page.setViewportSize({
    width: vp.width,
    height: Math.min(Math.max(height, vp.height), 8000),
  });
  await page.waitForTimeout(150);
  await page.screenshot({ path });
  await page.setViewportSize(vp);
}

/** Registers one test per size and theme that walks every scene and fails on any problem. */
export function audit(area: string, overrides: () => Overrides, list: Scene[]) {
  for (const [size, vp] of sizes)
    for (const theme of ["light", "dark"] as const) {
      test.describe(`${area} ${size} ${theme}`, () => {
        if (size === "phone") test.use({ hasTouch: true, isMobile: true, viewport: vp });
        test(`scenes`, async ({ page }) => {
          test.setTimeout(240_000);
          await page.setViewportSize(vp);
          await setTheme(page, theme);
          const m = await mount(page, overrides());
          const out: string[] = [];
          for (const sc of list) {
            if (sc.only && sc.only !== size) continue;
            m.problems.length = 0;
            const tag = `${sc.name}`;
            try {
              await page.goto(sc.route);
              // The watch page asks for its stream's state for ever, so the wait has an end.
              await page.waitForLoadState("networkidle", { timeout: 5000 }).catch(() => {});
              if (sc.expect) await sc.expect(page);
              if (sc.act) await sc.act(page);
              await page.waitForTimeout(250);
              const o = await overflow(page);
              if (o > 0) out.push(`${tag}: page overflow ${o}px`);
              for (const p of await layoutProblems(page, size === "phone", sc.within))
                out.push(`${tag}: ${p}`);
              for (const p of await focusRings(page, 6)) out.push(`${tag}: ${p}`);
              await wholePage(
                page,
                `${process.env.SHOTS ?? "/tmp"}/${area}-${size}-${theme}-${slug(sc.name)}.png`,
              );
              if (sc.dialog) {
                const bad = await dialogCycle(
                  page,
                  async () => {
                    await sc.dialog!.open(page);
                  },
                  sc.dialog.name,
                  async () => {
                    const r: string[] = [];
                    await page.waitForTimeout(250);
                    const inD = "[role=dialog], [role=alertdialog], dialog[open], [role=menu]";
                    for (const p of await layoutProblems(page, size === "phone", inD))
                      r.push(`${p} (in dialog)`);
                    for (const p of await focusRings(page, 4)) r.push(`${p} (in dialog)`);
                    await page.screenshot({
                      path: `${process.env.SHOTS ?? "/tmp"}/${area}-${size}-${theme}-${slug(sc.name)}-dialog.png`,
                    });
                    return r;
                  },
                );
                for (const p of bad) out.push(`${tag}: ${p}`);
              }
            } catch (e) {
              out.push(`${tag}: ${String(e).split("\n")[0]}`);
              await page
                .screenshot({
                  path: `${process.env.SHOTS ?? "/tmp"}/${area}-${size}-${theme}-${slug(sc.name)}-FAILED.png`,
                  fullPage: true,
                })
                .catch(() => {});
            }
            for (const p of m.problems)
              if (!/^console: (Failed to load resource|The user aborted)/.test(p))
                out.push(`${tag}: ${p}`);
          }
          // Tell the reader which scene each line belongs to, then fail.
          if (out.length)
            console.log(`${area} ${size} ${theme}:\n  ` + [...new Set(out)].join("\n  "));
          expect(out, `${area} ${size} ${theme}`).toEqual([]);
        });
      });
    }
}
