import { expect, test } from "@playwright/test";

// What a browser checks before it offers to install the app, asked of the browser itself. Works at
// the sign-in page, so it needs no account. Run through compose.test.yaml (`ui` service).

/** Loads the app and waits until the service worker controls it. */
async function waitForWorker(page: import("@playwright/test").Page) {
  await page.goto("./");
  await page.evaluate(async () => {
    await navigator.serviceWorker.ready;
    if (navigator.serviceWorker.controller) return;
    await new Promise((done) => {
      navigator.serviceWorker.addEventListener("controllerchange", done, { once: true });
    });
  });
}

test("the browser finds the app installable", async ({ page, context }) => {
  await waitForWorker(page);
  const cdp = await context.newCDPSession(page);
  const { errors, url } = await cdp.send("Page.getAppManifest");
  expect(url).toMatch(/\/manifest\.webmanifest$/);
  expect(errors).toEqual([]);
  const { installabilityErrors } = await cdp.send("Page.getInstallabilityErrors");
  expect(installabilityErrors).toEqual([]);
});

test("the service worker keeps out of everything but page loads", async ({ page }) => {
  const seen: { url: string; viaWorker: boolean }[] = [];
  page.on("response", (r) => seen.push({ url: r.url(), viaWorker: r.fromServiceWorker() }));
  await waitForWorker(page);
  await page.reload();
  await expect(page.getByRole("heading", { name: /sign in/i })).toBeVisible();
  const bypassed = seen.filter((r) => /\/(api|assets)\//.test(r.url));
  expect(bypassed.length).toBeGreaterThan(0);
  expect(bypassed.filter((r) => r.viaWorker)).toEqual([]);
  // Where the browser has static routing, those requests never even wake the worker.
  const routed = await page.evaluate(() =>
    performance
      .getEntriesByType("resource")
      .map((e) => e as PerformanceResourceTiming & { workerMatchedRouterSource?: string })
      .map((e) => e.workerMatchedRouterSource),
  );
  expect(routed.filter((source) => source !== undefined && source !== "network")).toEqual([]);
});

test("a page load with no server shows the offline page, then recovers", async ({
  page,
  context,
}) => {
  await waitForWorker(page);
  await context.setOffline(true);
  await page.goto("./findings?status=violation");
  await expect(page.getByRole("heading", { name: "predatarr is out of reach" })).toBeVisible();
  await context.setOffline(false);
  await page.getByRole("link", { name: "Try again" }).click();
  await expect(page.getByRole("heading", { name: "predatarr is out of reach" })).toHaveCount(0);
  await expect(page).toHaveURL(/findings\?status=violation$/);
});

test("nothing from the API ends up in the service worker's cache", async ({ page }) => {
  await waitForWorker(page);
  await page.reload();
  const cached = await page.evaluate(async () => {
    const urls: string[] = [];
    for (const name of await caches.keys()) {
      const cache = await caches.open(name);
      urls.push(...(await cache.keys()).map((r) => new URL(r.url).pathname));
    }
    return urls;
  });
  expect(cached).toEqual(["/offline.html"]);
});
