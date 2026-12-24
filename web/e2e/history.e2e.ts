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

function series(n: number) {
  const end = Date.UTC(2026, 9, 19);
  return Array.from({ length: n }, (_, i) => {
    const date = new Date(end - (n - 1 - i) * 86_400_000).toISOString().slice(0, 10);
    const hunts = i % 9 === 4 ? 0 : 3 + (i % 4);
    const checked = hunts * 4;
    return {
      date,
      findings:
        i < 6
          ? null
          : {
              total: 400,
              violation: Math.max(4, 60 - Math.round(i * 0.55) + (i % 5)),
              missing: Math.max(2, 25 - Math.round(i * 0.2)),
              unknown: 12 - (i % 4),
              ok: 300,
              ignored: 0,
              excluded: 0,
              audio: 0,
              subtitle: 0,
              quality: 0,
              blocked: 0,
            },
      hunts,
      failed_hunts: i % 17 === 0 ? 1 : 0,
      searches: hunts * 5,
      upgrades: hunts,
      checked,
      fixed: Math.round(checked * 0.35),
      imports: i % 6 === 0 ? 2 : 0,
      removals: i % 4 === 0 ? 1 + (i % 3) : 0,
    };
  });
}

test("the real server's history renders, filters and shows a table", async ({ page }) => {
  const problems: string[] = [];
  page.on("console", (m) => {
    if (m.type() === "error" && !/status of 401/.test(m.text())) problems.push(m.text());
  });
  page.on("pageerror", (e) => problems.push(e.message));
  await signIn(page);
  await page.goto("/history");
  await expect(page.getByRole("heading", { name: "History" })).toBeVisible();
  // The e2e stack has synced and hunted today: counts exist and so do searches.
  const tiles = page.getByRole("list", { name: "Summary" });
  await expect(tiles).toContainText("Needs fixing");
  await expect(
    tiles.getByText("Needs fixing").locator("xpath=following-sibling::*[1]"),
  ).not.toHaveText("—");
  await expect(page.getByRole("group", { name: /Items below target, with no file/ })).toBeVisible();

  await page.getByRole("button", { name: "7 days" }).click();
  await expect(page).toHaveURL(/days=7/);
  await expect(page.getByRole("button", { name: "7 days" })).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  await page.getByRole("combobox", { name: "Instance" }).selectOption({ label: "radarr" });
  await expect(page).toHaveURL(/instance=\d+/);
  await page.getByRole("button", { name: "Show as table" }).click();
  const rows = page.getByRole("table", { name: /Every value in the charts/ }).getByRole("row");
  await expect(rows).toHaveCount(1 + 7);
  expect(problems).toEqual([]);
});

for (const [name, viewport] of [
  ["desktop", { width: 1280, height: 800 }],
  ["phone", { width: 390, height: 780 }],
] as const) {
  test(`rich data on ${name}: charts, tooltip and no overflow`, async ({ page }) => {
    page.setViewportSize(viewport);
    const problems: string[] = [];
    page.on("console", (m) => {
      if (m.type() === "error" && !/status of 401/.test(m.text())) problems.push(m.text());
    });
    page.on("pageerror", (e) => problems.push(e.message));
    await page.route("**/api/v1/stats/history*", async (route) => {
      const days = Number(new URL(route.request().url()).searchParams.get("days") ?? "30");
      await route.fulfill({ json: { days: series(days) } });
    });
    await signIn(page);
    await page.goto("/history?days=90");
    const findings = page.getByRole("group", { name: /Items below target, with no file/ });
    await expect(findings).toBeVisible();

    await findings.scrollIntoViewIfNeeded();
    const box = await findings.boundingBox();
    if (!box) throw new Error("no chart box");
    await page.mouse.move(box.x + box.width * 0.6, box.y + 100);
    await expect(findings.getByText("Below target", { exact: true })).toBeVisible();
    // The legend sits outside the plot, so these are the tooltip's rows: every series at the day.
    await expect(findings.getByText("No file", { exact: true })).toBeVisible();
    await expect(findings.getByText("Can't tell", { exact: true })).toBeVisible();
    // Last: a picture of the whole page resizes the view for a moment, which can end the hover.
    await page.screenshot({ path: `/tmp/shots/history_${name}_hover.png`, fullPage: true });

    // Keyboard works too.
    await findings.focus();
    await page.keyboard.press("Home");
    await expect(findings).toContainText("Jul 22, 2026");

    const over = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    expect(over).toBeLessThanOrEqual(0);

    await page.emulateMedia({ colorScheme: "dark" });
    await page.mouse.move(box.x + box.width * 0.3, box.y + 100);
    await page.screenshot({ path: `/tmp/shots/history_${name}_dark.png`, fullPage: true });
    expect(problems).toEqual([]);
  });
}
