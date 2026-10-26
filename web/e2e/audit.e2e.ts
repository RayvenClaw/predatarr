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
  "/logs",
  "/upcoming",
  "/discovery",
  "/settings",
  "/no-such-page",
];

async function signIn(page: Page) {
  await page.goto("/");
  await page.getByLabel("Username").fill("admin");
  await page.getByLabel("Password").fill(password);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByRole("button", { name: "Sign in" })).toHaveCount(0);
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
    ["/discovery", "Upcoming anime", "/upcoming"],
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
    for (const name of ["Dashboard", "Settings", "Logs"]) {
      await expect(nav.getByRole("link", { name, exact: true })).toBeInViewport({ ratio: 1 });
    }
    // The smart indexing pages are folded behind one button, which shows too.
    await expect(nav.getByRole("button", { name: /Smart indexing/ })).toBeInViewport({ ratio: 1 });
    await expect(page.getByRole("button", { name: "Sign out" })).toBeInViewport({ ratio: 1 });
  });
}
