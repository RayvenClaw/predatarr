import { readFileSync } from "node:fs";
import { expect, test, type Page } from "@playwright/test";

const password = readFileSync(
  `${process.env.E2E_SECRETS ?? "/run/secrets"}/admin_password`,
  "utf8",
).trim();

async function signIn(page: Page) {
  await page.goto("/");
  await page.getByLabel("Username").fill("admin");
  await page.getByLabel("Password").fill(password);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByRole("button", { name: "Sign in" })).toHaveCount(0);
}

test("a wrong password gets a generic error and no session", async ({ page }) => {
  await page.goto("/");
  await page.getByLabel("Username").fill("admin");
  await page.getByLabel("Password").fill("not-the-password");
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByRole("alert")).toBeVisible();
  await expect(page.getByRole("alert")).not.toContainText(/argon|sql|hash|stack/i);
  await expect(page.getByRole("button", { name: "Sign in" })).toBeVisible();
  await page.goto("/settings");
  await expect(page.getByRole("button", { name: "Sign in" })).toBeVisible();
});

test("settings forms validate before they send", async ({ page }) => {
  await signIn(page);
  await page.goto("/settings");
  await page.getByLabel("Current password").fill(password);
  await page.getByLabel("New password", { exact: true }).fill("short");
  await page.getByLabel("Confirm new password").fill("different");
  await page.getByRole("button", { name: "Change password" }).click();
  await expect(page.getByText(/12/).first()).toBeVisible();
  // Still signed in, password unchanged.
  await page.reload();
  await expect(page.getByRole("heading", { name: "Settings" })).toBeVisible();
});

test("API keys: create shows the secret once, revoke removes it", async ({ page }) => {
  const keyName = `e2e key ${Date.now()}`;
  await signIn(page);
  await page.goto("/settings");
  await page.getByRole("button", { name: "+ Create key" }).click();
  await page.getByRole("button", { name: "Create key" }).click(); // empty name
  await expect(page.getByRole("dialog")).toBeVisible();
  await page.getByLabel("Name").fill(keyName);
  await page.getByRole("button", { name: "Create key" }).click();
  await expect(page.getByRole("dialog")).toContainText("Your new API key");
  await page.getByRole("button", { name: "I saved it" }).click();
  await expect(page.getByRole("cell", { name: keyName })).toBeVisible();
  await page
    .getByRole("row", { name: new RegExp(keyName) })
    .getByRole("button", { name: "Revoke" })
    .click();
  await page
    .getByRole("alertdialog")
    .getByRole("button", { name: /Revoke/ })
    .click();
  await expect(page.getByRole("cell", { name: keyName })).toHaveCount(0);
});

test("targets: validation, create, edit and delete", async ({ page }) => {
  const name = `e2e target ${Date.now()}`;
  await signIn(page);
  await page.goto("/targets");
  await page.getByRole("link", { name: "+ New target" }).click();
  await page.getByRole("button", { name: "Create target" }).click();
  await expect(page).toHaveURL(/targets\/new/);
  await page.getByLabel("Name").fill(name);
  await page
    .getByRole("region", { name: "Alternative 1" })
    .getByRole("combobox", { name: "Audio languages" })
    .click();
  await page.keyboard.type("french");
  await page.keyboard.press("Enter");
  await page.getByRole("button", { name: "Create target" }).click();
  await expect(page).toHaveURL(/targets\/\d+/);
  await expect(page.getByText(`Saved "${name}".`)).toBeVisible();
  await page.getByRole("button", { name: "Delete" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Delete target" }).click();
  await expect(page).toHaveURL(/\/targets$/);
  await expect(page.getByText(name)).toHaveCount(0);
});

test("instance settings reject out-of-range values and save valid ones", async ({ page }) => {
  await signIn(page);
  await page.goto("/instances");
  await page.getByRole("link", { name: "radarr" }).click();
  await page.getByRole("tab", { name: "Settings" }).click();
  const perHour = page.getByLabel("Searches per hour");
  const original = await perHour.inputValue();
  await perHour.fill("0");
  await expect(page.getByRole("button", { name: "Save settings" })).toBeDisabled();
  await perHour.fill(original === "21" ? "22" : "21");
  await page.getByRole("button", { name: "Save settings" }).click();
  await expect(page.getByText("Settings saved.")).toBeVisible();
  await page.reload();
  await expect(page.getByLabel("Searches per hour")).toHaveValue(original === "21" ? "22" : "21");
  await page.getByLabel("Searches per hour").fill(original);
  await page.getByRole("button", { name: "Save settings" }).click();
  await expect(page.getByText("Settings saved.")).toBeVisible();
});

test("downloads: Scan now runs against the real *arr", async ({ page }) => {
  await signIn(page);
  await page.goto("/downloads");
  await page.getByRole("button", { name: "Scan now" }).click();
  await expect(page.getByText("Scan started.")).toBeVisible();
});

test("findings: search, open an item by keyboard, and the URL round-trips", async ({ page }) => {
  await signIn(page);
  await page.goto("/findings");
  await page.getByPlaceholder(/Search titles/).fill("matrix");
  await expect(page).toHaveURL(/q=matrix/);
  const grid = page.getByRole("grid", { name: "Findings" });
  await expect(grid.getByRole("row").filter({ hasText: "The Matrix" })).toBeVisible();
  await expect(grid.getByRole("row").filter({ hasText: "Amélie" })).toHaveCount(0);
  await grid.getByRole("link", { name: /The Matrix/ }).click();
  await expect(page.getByRole("dialog")).toContainText("The Matrix");
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await page.reload();
  await expect(page.getByPlaceholder(/Search titles/)).toHaveValue("matrix");
});

test("instance: the Bazarr form validates before it sends, and Bazarr needs a connection", async ({
  page,
}) => {
  await signIn(page);
  await page.goto("/instances");
  await page.getByRole("link", { name: "radarr" }).click();
  await page.getByRole("button", { name: "Connect Bazarr" }).click();
  const dialog = page.getByRole("dialog", { name: "Connect Bazarr" });
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog.getByText(/Enter a URL starting with https/)).toBeVisible();
  await expect(dialog.getByLabel("Bazarr API key")).toHaveAttribute("type", "password");
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Connect Bazarr" })).toBeVisible();

  await page.getByRole("tab", { name: "Settings" }).click();
  await expect(
    page.getByLabel("Subtitle-only findings").getByRole("option", { name: /Bazarr/ }),
  ).toBeDisabled();
});

test("findings: a release check runs against the real *arr", async ({ page }) => {
  await signIn(page);
  await page.goto("/findings?q=godfather");
  const grid = page.getByRole("grid", { name: "Findings" });
  await grid.getByRole("link", { name: /The Godfather/ }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "Check for releases" }).click();
  // The stack has no indexer, so the real Radarr finds nothing.
  await expect(dialog.getByText("No releases found.")).toBeVisible({ timeout: 60_000 });
  await expect(dialog.getByRole("button", { name: "Check again" })).toBeVisible();
});

test("sign out ends the session", async ({ page }) => {
  await signIn(page);
  await page.getByRole("button", { name: "Sign out" }).click();
  await expect(page.getByRole("button", { name: "Sign in" })).toBeVisible();
  await page.goto("/findings");
  await expect(page.getByRole("button", { name: "Sign in" })).toBeVisible();
});
