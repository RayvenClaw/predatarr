import { expect, test } from "@playwright/test";
import { mount } from "./harness";

// The sidebar, connection line included, fits the screens the layout audit in e2e/ holds it to:
// every link down to Logs, the folded Smart indexing button and Sign out stay in view.
// 1366x768 is not held: it already scrolled the list before the connection icon, and the list's
// scroll shade shows it (Shell.module.css); the real-stack check in e2e/audit.e2e.ts still names it.
for (const viewport of [{ width: 1280, height: 800 }]) {
  test(`the whole sidebar fits a ${viewport.width}x${viewport.height} screen`, async ({ page }) => {
    await page.setViewportSize(viewport);
    await mount(page);
    await page.goto("/");
    const nav = page.getByRole("navigation", { name: "Main" });
    await expect(nav).toBeVisible();
    await expect(page.getByRole("link", { name: /^Connections:/ })).toBeVisible();
    for (const name of ["Dashboard", "Release filter", "Settings", "Logs"]) {
      await expect(nav.getByRole("link", { name, exact: true })).toBeInViewport({ ratio: 1 });
    }
    await expect(nav.getByRole("button", { name: /Smart indexing/ })).toBeInViewport({ ratio: 1 });
    await expect(page.getByRole("button", { name: "Sign out" })).toBeInViewport({ ratio: 1 });
    await expect(page.getByRole("link", { name: /^Connections:/ })).toBeInViewport({ ratio: 1 });
  });
}
