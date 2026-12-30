// Real Chromium against the built GUI (VITE dist) with a mocked /api/v1: no server, no data
// needed. See README in this folder's config for how to run it.
import { readFileSync, existsSync } from "node:fs";
import { extname, join } from "node:path";
import { expect, type Page, type Route } from "@playwright/test";
import { fake, NOW, responseOf, synth } from "./synth";

export const DIST = process.env.DIST ?? "/dist";
const TYPES: Record<string, string> = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".css": "text/css",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".woff2": "font/woff2",
  ".json": "application/json",
  ".webmanifest": "application/manifest+json",
};

export type Answer = unknown | ((req: { url: URL; body: unknown; method: string }) => unknown);
export type Overrides = Record<string, Answer>;

export const ME = { kind: "user", name: "admin" };

export interface Mock {
  calls: { method: string; path: string; body: unknown }[];
  problems: string[];
}

/**
 * Serves dist and answers /api/v1 from `overrides` ("METHOD /path" with `{x}` for segments), then from
 * the OpenAPI document. Records console errors, page errors and failed requests in `problems`.
 */
export async function mount(page: Page, overrides: Overrides = {}): Promise<Mock> {
  const mock: Mock = { calls: [], problems: [] };
  const compiled = Object.entries(overrides).map(([k, v]) => {
    const [method, pattern] = k.split(" ") as [string, string];
    return { method, re: new RegExp("^" + pattern.replace(/\{\w+\}/g, "[^/]+") + "$"), v };
  });
  page.on("console", (m) => {
    if (m.type() === "error") mock.problems.push(`console: ${m.text()}`);
  });
  page.on("pageerror", (e) => mock.problems.push(`pageerror: ${e.message}`));
  await page.route("http://app.test/**", async (route: Route) => {
    const req = route.request();
    const url = new URL(req.url());
    if (!url.pathname.startsWith("/api/")) {
      let file = join(DIST, url.pathname);
      if (!existsSync(file) || url.pathname === "/") file = join(DIST, "index.html");
      else if (!extname(file)) file = join(DIST, "index.html");
      await route.fulfill({
        body: readFileSync(file),
        contentType: TYPES[extname(file)] ?? "application/octet-stream",
        headers: { "cache-control": "no-store" },
      });
      return;
    }
    const path = url.pathname.replace(/^\/api\/v1/, "");
    let body: unknown;
    try {
      body = req.postDataJSON();
    } catch {
      body = undefined;
    }
    mock.calls.push({ method: req.method(), path, body });
    const hit = compiled.find((c) => c.method === req.method() && c.re.test(path));
    if (hit) {
      const v = typeof hit.v === "function" ? hit.v({ url, body, method: req.method() }) : hit.v;
      if (v && typeof v === "object" && "__status" in v) {
        const s = v as { __status: number; body?: unknown };
        await route.fulfill({ status: s.__status, json: s.body ?? null });
      } else await route.fulfill({ json: v });
      return;
    }
    if (path === "/events")
      return route.fulfill({ body: ":ok\n\n", contentType: "text/event-stream" });
    if (path === "/auth/me") return route.fulfill({ json: ME });
    // Or "What's new" would open over every page; the arrow beside the brand stays.
    if (path === "/system/updates")
      return route.fulfill({ json: { ...fake<object>("GET", "/system/updates"), unseen: false } });
    const r = responseOf(req.method(), path);
    if (!r.found) {
      mock.problems.push(`unmocked ${req.method()} ${path}`);
      return route.fulfill({
        status: 404,
        json: { error: { code: "not_found", message: "Not found.", request_id: "x" } },
      });
    }
    if (r.status === 204 || !r.schema) return route.fulfill({ status: r.status });
    await route.fulfill({ status: r.status, json: synth(r.schema, path.split("/").pop() ?? "") });
  });
  return mock;
}

export { NOW };

export const sizes = [
  ["desktop", { width: 1280, height: 800 }],
  ["phone", { width: 390, height: 844 }],
] as const;

/** Sideways overflow of the page, in px. */
export const overflow = (page: Page) =>
  page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);

/**
 * What the audit looks at on the visible page: controls under 24 px high (phone only), text cut off
 * without an ellipsis, and children sticking out of a non-scrolling parent.
 */
export async function layoutProblems(
  page: Page,
  phone: boolean,
  within = "body",
): Promise<string[]> {
  return page.evaluate(
    ({ phone, within }) => {
      const out: string[] = [];
      const root = document.querySelector(within) ?? document.body;
      const vis = (el: Element) => {
        const r = el.getBoundingClientRect();
        const cs = getComputedStyle(el);
        return r.width > 0 && r.height > 0 && cs.visibility !== "hidden" && cs.display !== "none";
      };
      const label = (el: Element) =>
        `${el.tagName.toLowerCase()}[${(el.getAttribute("aria-label") ?? el.textContent ?? "").trim().slice(0, 40)}]`;
      if (phone)
        for (const el of root.querySelectorAll(
          "button, a[href], select, input:not([type=hidden]):not([type=checkbox]):not([type=radio]), [role=tab], [role=menuitem]",
        )) {
          if (!vis(el)) continue;
          if ((el as HTMLElement).closest("[hidden], [inert]")) continue;
          const cs = getComputedStyle(el);
          // Inline links inside a sentence are exempt.
          if (el.tagName === "A" && cs.display === "inline") continue;
          if (el.getAttribute("class")?.includes("srOnly")) continue;
          const r = el.getBoundingClientRect();
          if (r.width <= 1) continue;
          if (r.height < 24) out.push(`small ${label(el)} ${Math.round(r.height)}px`);
        }
      for (const el of root.querySelectorAll("*")) {
        if (!vis(el)) continue;
        const cs = getComputedStyle(el);
        const clipsX = ["hidden", "clip"].includes(cs.overflowX);
        if (
          clipsX &&
          el.scrollWidth > el.clientWidth + 1 &&
          cs.textOverflow !== "ellipsis" &&
          el.children.length === 0 &&
          (el.textContent ?? "").trim() &&
          !cs.whiteSpace.startsWith("pre")
        ) {
          // The visually-hidden pattern clips on purpose.
          if (el.clientWidth <= 1) continue;
          out.push(`clipped text ${label(el)} ${el.scrollWidth}>${el.clientWidth}`);
        }
        const p = el.parentElement;
        if (p && p !== document.body && vis(p) && !el.closest("thead")) {
          const pc = getComputedStyle(p);
          if (
            ["visible"].includes(pc.overflowX) &&
            getComputedStyle(el).position !== "absolute" &&
            getComputedStyle(el).position !== "fixed"
          ) {
            const a = el.getBoundingClientRect();
            const b = p.getBoundingClientRect();
            if (
              a.right > Math.max(b.right, 0) + 2 &&
              a.right > document.documentElement.clientWidth + 1 &&
              b.right <= document.documentElement.clientWidth + 1 &&
              a.width > 0
            )
              out.push(
                `off-screen ${label(el)} right ${Math.round(a.right)} > ${document.documentElement.clientWidth}`,
              );
          }
        }
      }
      return [...new Set(out)];
    },
    { phone, within },
  );
}

/** Focus ring visible: tab through the first `n` stops and demand an outline or box-shadow on each. */
export async function focusRings(page: Page, n = 12): Promise<string[]> {
  const bad: string[] = [];
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  for (let i = 0; i < n; i++) {
    await page.keyboard.press("Tab");
    const r = await page.evaluate(() => {
      const el = document.activeElement as HTMLElement | null;
      if (!el || el === document.body) return null;
      const cs = getComputedStyle(el);
      const ring =
        (cs.outlineStyle !== "none" && parseFloat(cs.outlineWidth) > 0) ||
        (cs.boxShadow !== "none" && cs.boxShadow !== "");
      const r = el.getBoundingClientRect();
      return {
        ring,
        tag: el.tagName,
        text: (el.getAttribute("aria-label") ?? el.textContent ?? "").trim().slice(0, 30),
        on: r.width > 0,
      };
    });
    if (r && r.on && !r.ring) bad.push(`no focus ring on ${r.tag}[${r.text}]`);
  }
  return bad;
}

/** Opens a dialog by `open()`, checks it, closes it with Escape, and returns problems. */
export async function dialogCycle(
  page: Page,
  open: () => Promise<void>,
  name?: string | RegExp,
  during?: () => Promise<string[]>,
): Promise<string[]> {
  const bad: string[] = [];
  const any = page.locator("[role=dialog], [role=alertdialog], dialog[open], [role=menu]");
  const before = await any.count();
  await open();
  try {
    await expect.poll(() => any.count(), { timeout: 5000 }).toBeGreaterThan(before);
  } catch {
    return [`dialog ${String(name)} did not open`];
  }
  const inside = await page.evaluate(
    () =>
      !!document.activeElement?.closest("dialog, [role=dialog], [role=alertdialog], [role=menu]"),
  );
  if (!inside) bad.push(`focus not inside dialog ${String(name ?? "")}`);
  if (during) bad.push(...(await during()));
  await page.keyboard.press("Escape");
  try {
    await expect.poll(() => any.count(), { timeout: 3000 }).toBe(before);
  } catch {
    bad.push(`Escape did not close dialog ${String(name ?? "")}`);
  }
  return bad;
}

export async function setTheme(page: Page, theme: "light" | "dark") {
  await page.emulateMedia({ colorScheme: theme });
  await page.addInitScript((t) => localStorage.setItem("predatarr.theme", t), theme);
}
