import { expect, test } from "@playwright/test";
import { mount } from "./harness";

// The sidebar, connection line included, fits the screens the layout audit in e2e/ holds it to:
// every link down to Logs, the folded Smart indexing button and Sign out stay in view.
for (const viewport of [
  { width: 1280, height: 800 },
  { width: 1366, height: 768 },
]) {
  test(`the whole sidebar fits a ${viewport.width}x${viewport.height} screen`, async ({ page }) => {
    await page.setViewportSize(viewport);
    await mount(page);
    await page.goto("/");
    const nav = page.getByRole("navigation", { name: "Main" });
    await expect(nav).toBeVisible();
    await expect(page.getByRole("link", { name: /^Connections:/ })).toBeVisible();
    // Every task is in view: two single pages and five sections folded behind a button.
    for (const name of [/^Dashboard$/, /^Downloads/]) {
      await expect(nav.getByRole("link", { name })).toBeInViewport({ ratio: 1 });
    }
    for (const name of ["Media", "Upgrades", "Discover", "Indexing", "Setup"]) {
      await expect(nav.getByRole("button", { name })).toBeInViewport({ ratio: 1 });
    }
    // The longest section open: its nine pages and the tasks around it still fit.
    await page.goto("/indexers");
    for (const name of ["Answer statistics", "Cache and health"]) {
      await expect(nav.getByRole("link", { name, exact: true })).toBeInViewport({ ratio: 1 });
    }
    await expect(nav.getByRole("button", { name: "Setup" })).toBeInViewport({ ratio: 1 });
    await expect(page.getByRole("button", { name: "Sign out" })).toBeInViewport({ ratio: 1 });
    await expect(page.getByRole("link", { name: /^Connections:/ })).toBeInViewport({ ratio: 1 });
  });
}
