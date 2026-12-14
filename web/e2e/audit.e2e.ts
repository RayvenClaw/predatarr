import { readFileSync } from "node:fs";
import { expect, test, type Page } from "@playwright/test";
import { expectDashboardAligned } from "./layout";

const password = readFileSync(
  `${process.env.E2E_SECRETS ?? "/run/secrets"}/admin_password`,
  "utf8",
).trim();

const routes = [
  "/",
  "/findings",
  "/findings?status=violation",
  "/targets",
  "/targets/new",
  "/instances",
  "/indexers",
  "/indexers/sync",
  "/indexers/import",
  "/indexers/cache",
  "/indexers/filter",
  "/titles",
  "/activity",
  "/history",
  "/history?days=365",
  "/downloads",
  "/downloads/claims",
  "/logs",
  "/streams",
  "/upcoming",
  "/discovery",
  "/settings/account",
  "/settings/connections",
  "/settings/access",
  "/settings/data",
  "/settings/system",
  "/no-such-page",
];

async function signIn(page: Page) {
  await page.goto("/");
  await page.getByLabel("Username").fill("admin");
  await page.getByLabel("Password").fill(password);
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  await expect(page.getByRole("button", { name: "Sign in", exact: true })).toHaveCount(0);
}

for (const [name, viewport] of [
  ["desktop", { width: 1280, height: 800 }],
  ["phone", { width: 390, height: 780 }],
] as const) {
  test(`every page is clean on ${name}`, async ({ page }) => {
    test.setTimeout(180_000);
    page.setViewportSize(viewport);
    const problems: string[] = [];
    page.on("console", (m) => {
      if (m.type() === "error" && !/status of 401/.test(m.text()))
        problems.push(`console: ${m.text()}`);
    });
    page.on("pageerror", (e) => problems.push(`pageerror: ${e.message}`));
    page.on("response", (r) => {
      if (r.status() >= 400 && !/auth\/me/.test(r.url()))
        problems.push(`http ${r.status()} ${r.url()}`);
    });
    await signIn(page);
    for (const route of routes) {
      await page.goto(route);
      await page.waitForLoadState("networkidle");
      const over = await page.evaluate(
        () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
      );
      if (over > 0) problems.push(`${route}: horizontal overflow ${over}px`);
      await page.screenshot({
        path: `/tmp/shots/${name}${route.replace(/[^a-z]+/gi, "_")}.png`,
        fullPage: true,
      });
    }
    // Instance and target detail pages through real links.
    const hrefs: string[] = [];
    for (const list of ["/instances", "/targets"]) {
      await page.goto(list);
      await page.waitForLoadState("networkidle");
      for (const link of await page.locator("main a[href]").all()) {
        hrefs.push((await link.getAttribute("href")) ?? "");
      }
    }
    {
      for (const href of hrefs) {
        if (!/^\/(instances|targets)\/\d+/.test(href)) continue;
        const tabs = href.startsWith("/instances")
          ? ["", "?tab=assignments", "?tab=settings", "?tab=preflight"]
          : [""];
        for (const q of tabs) {
          await page.goto(href + q);
          await page.waitForLoadState("networkidle");
          const over = await page.evaluate(
            () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
          );
          if (over > 0) problems.push(`${href}: horizontal overflow ${over}px`);
          await page.screenshot({
            path: `/tmp/shots/${name}${(href + q).replace(/[^a-z0-9]+/gi, "_")}.png`,
            fullPage: true,
          });
        }
      }
    }
    expect(problems).toEqual([]);
  });
}

for (const [name, viewport] of [
  ["desktop", { width: 1280, height: 800 }],
  ["phone", { width: 390, height: 780 }],
] as const) {
  test(`controls side by side line up on ${name}`, async ({ page }) => {
    test.setTimeout(180_000);
    await page.setViewportSize(viewport);
    await signIn(page);
    const problems: string[] = [];
    for (const route of routes) {
      await page.goto(route);
      await page.waitForLoadState("networkidle");
      const off = await page.evaluate(() => {
        const controls = [
          ...document.querySelectorAll(
            'main button, main a[class*="button"], main select, main input:not([type=checkbox]):not([type=radio])',
          ),
        ].filter((e) => {
          const r = e.getBoundingClientRect();
          // The buttons of a segmented control sit inside its frame; a chip's cross inside a field.
          return r.width > 1 && r.height > 1 && !e.closest('[class*="range"], [class*="chip"]');
        });
        const named = (e: Element) =>
          e.getAttribute("aria-label") ?? e.textContent?.trim().slice(0, 40) ?? e.tagName;
        const out: string[] = [];
        for (const a of controls) {
          for (const b of controls) {
            if (a === b || a.contains(b) || b.contains(a) || !a.parentElement?.parentElement)
              continue;
            // Only neighbours in one row: within a shared grandparent, overlapping vertically.
            if (!a.parentElement.parentElement.contains(b)) continue;
            const [ra, rb] = [a.getBoundingClientRect(), b.getBoundingClientRect()];
            const overlap = Math.min(ra.bottom, rb.bottom) - Math.max(ra.top, rb.top);
            if (overlap < Math.min(ra.height, rb.height) / 2) continue;
            const middle = Math.abs(ra.top + ra.bottom - rb.top - rb.bottom) / 2;
            if (middle > 1) out.push(`${named(a)} is ${middle}px off ${named(b)}`);
          }
        }
        return out;
      });
      problems.push(...off.map((o) => `${route}: ${o}`));
    }
    expect(problems).toEqual([]);
  });
}

test("no shared table scrolls sideways on a phone: its rows are cards", async ({ page }) => {
  test.setTimeout(180_000);
  await page.setViewportSize({ width: 390, height: 780 });
  await signIn(page);
  const problems: string[] = [];
  let tables = 0;
  for (const route of [...routes, "/instances/1?tab=preflight"]) {
    await page.goto(route);
    await page.waitForLoadState("networkidle");
    const found = await page.evaluate(() =>
      [...document.querySelectorAll('main table[class*="tableCards"]')].map((t) => {
        const box = t.parentElement as HTMLElement;
        return box.scrollWidth - box.clientWidth;
      }),
    );
    tables += found.length;
    found.forEach((over, i) => {
      if (over > 0) problems.push(`${route} table ${i}: ${over}px wider than its box`);
    });
  }
  expect(problems).toEqual([]);
  expect(tables).toBeGreaterThan(3);
});

test("Settings' section links jump to their card", async ({ page }) => {
  await page.setViewportSize({ width: 1400, height: 500 });
  await signIn(page);
  await page.goto("/settings/system");
  const nav = page.getByRole("navigation", { name: "Settings sections" });
  await nav.getByRole("link", { name: "Audit log" }).click();
  await expect(page.getByRole("heading", { name: "Audit log" })).toBeInViewport();
});

test("the dashboard leaves the accent to one action: no card's Sync now takes it", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1400, height: 900 });
  await signIn(page);
  await page.goto("/");
  const sync = page.getByRole("button", { name: "Sync now" });
  await expect(sync).toHaveCount(2);
  for (const button of await sync.all()) {
    await expect(button).not.toHaveClass(/primary/);
  }
});

test("every sub-page leads back up through its breadcrumb", async ({ page }) => {
  await signIn(page);
  for (const [path, parent, parentPath] of [
    ["/indexers/sync", "Indexers", "/indexers"],
    ["/indexers/import", "Indexers", "/indexers"],
    ["/indexers/cache", "Smart indexing flow", "/smart-indexing"],
    ["/indexers/stats", "Indexers", "/indexers"],
    ["/titles", "Smart indexing flow", "/smart-indexing"],
    ["/indexers/filter", "Smart indexing flow", "/smart-indexing"],
    ["/smart-indexing/stats", "Smart indexing flow", "/smart-indexing"],
    ["/discovery", "Upcoming", "/upcoming"],
    ["/targets/new", "Targets", "/targets"],
    ["/instances/1", "Instances", "/instances"],
    ["/instances/1?tab=settings", "Instances", "/instances"],
    ["/instances/999", "Instances", "/instances"],
  ] as const) {
    await page.goto(path);
    const trail = page.getByRole("navigation", { name: "Breadcrumb" });
    const current = await trail.locator('[aria-current="page"]').textContent();
    await expect(page.getByRole("heading", { level: 1 })).toHaveText(current ?? "");
    await trail.getByRole("link", { name: parent }).click();
    await expect(page).toHaveURL(new RegExp(`${parentPath}$`));
  }
  // Top-level pages need none: the sidebar marks them.
  await page.goto("/findings");
  await expect(page.getByRole("heading", { level: 1, name: "Findings" })).toBeVisible();
  await expect(page.getByRole("navigation", { name: "Breadcrumb" })).toHaveCount(0);
});

test("dashboard cards side by side line up section by section", async ({ page }) => {
  await page.setViewportSize({ width: 1400, height: 900 });
  await signIn(page);
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Hunting" })).toHaveCount(2);
  await expectDashboardAligned(page);
});

for (const viewport of [
  { width: 1280, height: 800 },
  { width: 1366, height: 768 },
]) {
  test(`the whole sidebar fits a ${viewport.width}x${viewport.height} screen`, async ({ page }) => {
    await page.setViewportSize(viewport);
    await signIn(page);
    const nav = page.getByRole("navigation", { name: "Main" });
    for (const name of [/^Dashboard$/, /^Downloads/]) {
      await expect(nav.getByRole("link", { name })).toBeInViewport({ ratio: 1 });
    }
    // The other tasks are folded behind one button each, which all show.
    for (const name of ["Media", "Upgrades", "Discover", "Indexing", "Setup"]) {
      await expect(nav.getByRole("button", { name })).toBeInViewport({ ratio: 1 });
    }
    await expect(page.getByRole("button", { name: "Sign out" })).toBeInViewport({ ratio: 1 });
  });
}
