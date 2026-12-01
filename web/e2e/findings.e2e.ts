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
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  await expect(page.getByRole("button", { name: "Sign in", exact: true })).toHaveCount(0);
}

/** The last language field of More filters, open, in a fresh dialog. */
async function openSubtitlesLack(page: Page) {
  await page.goto("/findings");
  await page.getByRole("button", { name: "More filters" }).click();
  const dialog = page.getByRole("dialog", { name: "More filters" });
  const field = dialog.getByRole("combobox", { name: "Subtitles lack" });
  await field.focus();
  const list = dialog.getByRole("listbox", { name: "Subtitles lack" });
  await expect(list).toBeVisible();
  return { field, list };
}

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
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  await expect(page.getByRole("button", { name: "Sign in", exact: true })).toHaveCount(0);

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
  await page.getByPlaceholder("Search messages, targets and fields…").fill("dispatched");
  await expect(page.getByRole("log", { name: "Log lines" })).toContainText("dispatched");

  expect(errors).toEqual([]);
});

test("More filters shows a language list whole, above the dialog's edge", async ({ page }) => {
  await signIn(page);
  for (const size of [
    { width: 1280, height: 720 },
    { width: 390, height: 700 },
  ]) {
    await page.setViewportSize(size);
    const { list } = await openSubtitlesLack(page);
    for (const option of [list.getByRole("option").nth(0), list.getByRole("option").nth(4)]) {
      await expect(option).toBeInViewport();
      // A press at its centre lands on the option, not on the dialog's footer or the page.
      const hit = await option.evaluate((el) => {
        const r = el.getBoundingClientRect();
        return el.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2));
      });
      expect(hit, `option at ${size.width}x${size.height}`).toBe(true);
    }
  }
});

test("More filters closes a language list once its field scrolls out of sight", async ({
  page,
}) => {
  await signIn(page);
  await page.setViewportSize({ width: 390, height: 360 });
  const { field, list } = await openSubtitlesLack(page);
  // Focus scrolled the dialog down to the field; the wheel over the field scrolls it back up.
  const box = await field.boundingBox();
  if (!box) throw new Error("no field");
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.wheel(0, -1000);
  await expect(field).toHaveAttribute("aria-expanded", "false");
  await expect(list).toBeHidden();
  await expect(field).toBeFocused();
});
