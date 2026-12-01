import { readFileSync } from "node:fs";
import { expect, test, type Page } from "@playwright/test";

// Target presets, media servers and the compliance trend, in a real browser against the real
// server (docs/specs/target-presets.md, media-servers.md, compliance-trend.md).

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

/** Console errors and uncaught exceptions of a page, to assert there were none. */
function watch(page: Page) {
  const problems: string[] = [];
  page.on("console", (m) => {
    if (m.type() === "error" && !/status of 401/.test(m.text())) problems.push(m.text());
  });
  page.on("pageerror", (e) => problems.push(e.message));
  return problems;
}

/** An API call as the signed-in page (same origin, so the CSRF check sees its address). */
async function api(page: Page, method: "GET" | "DELETE", path: string) {
  const base = new URL(page.url()).origin;
  const r = await page.request.fetch(`${base}/api/v1${path}`, {
    method,
    headers: { origin: base, "content-type": "application/json" },
  });
  return { status: r.status(), body: r.status() === 204 ? null : await r.json() };
}

test("a target goes out as a preset file and comes back in under a free name", async ({ page }) => {
  const problems = watch(page);
  await signIn(page);
  await page.goto("/targets");
  await expect(page.getByRole("heading", { name: "Targets" })).toBeVisible();

  // Export the first target and read the file the browser saved.
  const first = page.getByRole("button", { name: "Export", exact: true }).first();
  const [download] = await Promise.all([page.waitForEvent("download"), first.click()]);
  expect(download.suggestedFilename()).toMatch(/^predatarr-preset-[A-Za-z0-9-]+\.json$/);
  const path = await download.path();
  const file = JSON.parse(readFileSync(path, "utf8"));
  expect(file.format).toBe("predatarr-target-preset");
  expect(file.version).toBe(1);
  expect(file.targets).toHaveLength(1);
  // Nothing of the install is in it.
  const text = JSON.stringify(file);
  for (const leak of ["used_by", "updated_at", "instance_id", "api_key", "base_url"]) {
    expect(text).not.toContain(`"${leak}"`);
  }
  const name: string = file.targets[0].name;

  // Import it: the name is taken, so it is saved under a free one.
  await page.getByRole("button", { name: "Import preset" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Preset file").setInputFiles(path);
  await expect(dialog.getByText(new RegExp(`${name} — \\d+ alternative`))).toBeVisible();
  await dialog.getByRole("button", { name: /^Import 1 target$/ }).click();
  await expect(dialog.getByText(/Imported\. Assign them/)).toBeVisible();
  await expect(dialog.getByText(`(the name “${name}” was taken)`)).toBeVisible();
  const link = dialog.getByRole("link", { name: `${name} (2)` });
  await expect(link).toBeVisible();
  await dialog.getByRole("button", { name: "Done" }).click();
  // The list refreshed, and the new target is not used by any instance.
  const row = page.getByRole("listitem").filter({ hasText: `${name} (2)` });
  await expect(row).toBeVisible();
  await expect(row.getByText("Unused")).toBeVisible();

  // A file that is not a preset is refused before anything is sent.
  await page.getByRole("button", { name: "Import preset" }).click();
  await page
    .getByRole("dialog")
    .getByLabel("Preset file")
    .setInputFiles({
      name: "x.json",
      mimeType: "application/json",
      buffer: Buffer.from('{"hello":1}'),
    });
  await expect(page.getByRole("dialog").getByText(/not a predatarr target preset/)).toBeVisible();
  await expect(
    page.getByRole("dialog").getByRole("button", { name: "Import", exact: true }),
  ).toBeDisabled();
  await page.getByRole("button", { name: "Cancel" }).click();

  // Clean up what this test made, so other specs see the library they expect.
  const targets = await api(page, "GET", "/targets");
  for (const t of targets.body as { id: number; name: string }[]) {
    if (t.name === `${name} (2)`)
      expect((await api(page, "DELETE", `/targets/${t.id}`)).status).toBe(204);
  }
  expect(problems).toEqual([]);
});

test("a media server is added, tested, edited without its key, and removed", async ({ page }) => {
  const problems = watch(page);
  await signIn(page);
  // A run that stopped half way must not leave its server behind.
  const old = await api(page, "GET", "/media-servers");
  for (const m of old.body as { id: number; name: string }[]) {
    if (m.name.startsWith("e2e media")) await api(page, "DELETE", `/media-servers/${m.id}`);
  }
  await page.goto("/settings/connections");
  const card = page.getByRole("region", { name: "Media servers" });
  await expect(card).toBeVisible();

  await card.getByRole("button", { name: /Add server/ }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Name").fill("e2e media");
  await dialog.getByLabel("Address").fill("http://127.0.0.1:9");
  await dialog.getByLabel("API key").fill("e2e-secret-key-1");
  await dialog.getByRole("button", { name: "Add server" }).click();
  await expect(dialog.getByText(/allow plain http/)).toBeVisible();
  await dialog.getByRole("checkbox", { name: /Allow plain http/ }).check();
  await dialog.getByRole("button", { name: "Add server" }).click();
  await expect(dialog).toHaveCount(0);

  const row = card.getByRole("row", { name: /e2e media/ });
  await expect(row).toBeVisible();
  await expect(row.getByText("127.0.0.1")).toBeVisible();
  // Neither the key nor the port is on the page, nor in the list the API gave.
  await expect(page.locator("body")).not.toContainText("e2e-secret-key-1");
  const listed = await api(page, "GET", "/media-servers");
  expect(JSON.stringify(listed.body)).not.toContain("e2e-secret-key-1");
  expect(JSON.stringify(listed.body)).not.toContain(":9");

  // Nothing listens there: the test says so in words.
  await row.getByRole("button", { name: "Test" }).click();
  await expect(row.getByText("The server could not be reached.")).toBeVisible();

  // An edit that types neither address nor key keeps what is stored.
  await row.getByRole("button", { name: "Edit" }).click();
  await page.getByRole("dialog").getByLabel("Name").fill("e2e media 2");
  await page.getByRole("dialog").getByRole("button", { name: "Save" }).click();
  await expect(card.getByRole("row", { name: /e2e media 2/ })).toBeVisible();
  const kept = await api(page, "GET", "/media-servers");
  expect((kept.body as { summary: string }[])[0]?.summary).toBe("127.0.0.1");

  await card.getByRole("button", { name: "Delete" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Delete server" }).click();
  await expect(card.getByText("No media server yet")).toBeVisible();
  expect(problems).toEqual([]);
});

test("the history shows the share of files meeting their target, per instance and target", async ({
  page,
}) => {
  const problems = watch(page);
  await signIn(page);
  await page.goto("/history");
  const heading = page.getByRole("heading", { name: "Files meeting their target" });
  await expect(heading).toBeVisible();
  const chart = page.getByRole("group", { name: /Share of files that meet their target/ });
  await expect(chart).toBeVisible();

  const table = page.getByRole("table", { name: "Shares of files meeting their target" });
  await expect(table.getByRole("row", { name: /radarr.*Instance/ })).toBeVisible();
  await expect(table.getByRole("row", { name: /sonarr.*Instance/ })).toBeVisible();
  // The synced library was judged by at least one target: its row carries a share.
  const target = table.getByRole("row", { name: /Target/ }).first();
  await expect(target).toBeVisible();
  await expect(target).toContainText(/\d+\.\d %/);

  // The running version is marked.
  await expect(page.getByRole("list", { name: "Changes in this period" })).toContainText(
    /Version \S+/,
  );

  // Drawing a row adds its line to the legend.
  await target.getByRole("button", { name: "Show on chart" }).click();
  await expect(target.getByRole("button", { name: "Hide on chart" })).toBeVisible();
  const picked = (await target.locator("td").first().innerText()).trim();
  await expect(
    page.getByRole("list", { name: "Legend" }).filter({ hasText: "All files" }),
  ).toContainText(picked);

  // One instance only narrows the rows to it.
  await page.getByRole("combobox", { name: "Instance" }).selectOption({ label: "radarr" });
  await expect(table.getByRole("row", { name: /sonarr.*Instance/ })).toHaveCount(0);
  // The hourly view has no trend card.
  await page.getByRole("button", { name: "Hourly" }).click();
  await expect(heading).toHaveCount(0);
  expect(problems).toEqual([]);
});
