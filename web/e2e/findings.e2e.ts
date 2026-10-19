import { readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";

const password = readFileSync(
  `${process.env.E2E_SECRETS ?? "/run/secrets"}/admin_password`,
  "utf8",
).trim();

test("sign in and read the real library's findings", async ({ page }) => {
  // Any console error fails the test: CSP violations (e.g. a blocked
  // <style>) and React errors both surface there.
  const errors: string[] = [];
  page.on("console", (m) => {
    // The signed-out /auth/me check answers 401 by design; the browser logs it.
    if (m.type() === "error" && !/status of 401/.test(m.text())) errors.push(m.text());
  });
  page.on("pageerror", (e) => errors.push(e.message));

  await page.goto("/");
  await page.getByLabel("Username").fill("admin");
  await page.getByLabel("Password").fill(password);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByRole("button", { name: "Sign in" })).toHaveCount(0);

  await page.goto("/findings?status=violation");
  const grid = page.getByRole("grid", { name: "Findings" });
  const row = (title: string) => grid.getByRole("row").filter({ hasText: title });
  await expect(row("The Matrix")).toContainText("Subtitles");
  await expect(row("Amélie")).toContainText("Audio");
  await expect(row("Breaking Bad S01E02")).toContainText("Subtitles");
  await expect(row("Inception")).toHaveCount(0);

  // The drawer explains an inferred OK.
  await page.goto("/findings?status=ok");
  await row("Das Boot").getByRole("link").click();
  const drawer = page.getByRole("dialog");
  await expect(drawer).toContainText("Das Boot");
  await expect(drawer).toContainText("release name");
  await page.getByRole("button", { name: "Close details" }).click();
  await expect(drawer).toHaveCount(0);

  // M2: the real hunt for the missing movie shows up on the Activity page,
  // and the Logs page tails the server log.
  await page.goto("/activity");
  const hunts = page.getByRole("list", { name: "Hunts" });
  await expect(hunts.getByRole("link", { name: "The Godfather" })).toBeVisible();
  await page.goto("/logs");
  // Filter on the server: the tail alone holds only the newest lines, and other tests add many.
  await page.getByPlaceholder("Search messages…").fill("dispatched");
  await expect(page.getByRole("log", { name: "Log lines" })).toContainText("dispatched");

  expect(errors).toEqual([]);
});
