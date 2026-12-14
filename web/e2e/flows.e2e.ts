import { readFileSync } from "node:fs";
import { expect, request, test, type Page } from "@playwright/test";

const password = readFileSync(
  `${process.env.E2E_SECRETS ?? "/run/secrets"}/admin_password`,
  "utf8",
).trim();

/** The sidebar; a breadcrumb can name the same page. */
const nav = (page: Page) => page.getByRole("navigation", { name: "Main" });

/** Clicks a sidebar link, opening the folded tasks first when it sits in one of them. */
async function navTo(page: Page, name: string, exact = false) {
  const link = nav(page).getByRole("link", { name, exact }).first();
  if (!(await link.isVisible())) {
    const folded = nav(page).locator('button[aria-expanded="false"]');
    while (await folded.count()) await folded.first().click();
  }
  await link.click();
}

async function signIn(page: Page) {
  await page.goto("/");
  await page.getByLabel("Username").fill("admin");
  await page.getByLabel("Password").fill(password);
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  await expect(page.getByRole("button", { name: "Sign in", exact: true })).toHaveCount(0);
}

test("a wrong password gets a generic error and no session", async ({ page }) => {
  await page.goto("/");
  await page.getByLabel("Username").fill("admin");
  await page.getByLabel("Password").fill("not-the-password");
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  await expect(page.getByRole("alert")).toBeVisible();
  await expect(page.getByRole("alert")).not.toContainText(/argon|sql|hash|stack/i);
  await expect(page.getByRole("button", { name: "Sign in", exact: true })).toBeVisible();
  await page.goto("/settings");
  await expect(page.getByRole("button", { name: "Sign in", exact: true })).toBeVisible();
});

test("settings forms validate before they send", async ({ page }) => {
  await signIn(page);
  await page.goto("/settings/account");
  await page.getByLabel("Current password").fill(password);
  await page.getByLabel("New password", { exact: true }).fill("short");
  await page.getByLabel("Confirm new password").fill("different");
  await page.getByRole("button", { name: "Change password" }).click();
  await expect(page.getByText(/12/).first()).toBeVisible();
  // Still signed in, password unchanged.
  await page.reload();
  await expect(page.getByLabel("Current password")).toBeVisible();
});

test("API keys: create shows the secret once, revoke removes it", async ({ page }) => {
  const keyName = `e2e key ${Date.now()}`;
  await signIn(page);
  await page.goto("/settings/access");
  await page.getByRole("button", { name: "Create API key", exact: true }).click();
  // The dialog's own button: the page's button behind it has the same name.
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "Create API key" }).click(); // empty name
  await expect(dialog).toBeVisible();
  await dialog.getByLabel("Name").fill(keyName);
  await dialog.getByRole("button", { name: "Create API key" }).click();
  await expect(page.getByRole("dialog")).toContainText("Your new API key");
  await page.getByRole("button", { name: "I saved it" }).click();
  const keys = page.getByRole("table", { name: "API keys" });
  await expect(keys.getByRole("cell", { name: keyName })).toBeVisible();
  await page.goto("/settings/system");
  await expect(page.getByRole("table", { name: "Audit log" })).toContainText(keyName);
  await page.goBack();
  await keys
    .getByRole("row", { name: new RegExp(keyName) })
    .getByRole("button", { name: "Revoke" })
    .click();
  await page
    .getByRole("alertdialog")
    .getByRole("button", { name: /Revoke/ })
    .click();
  await expect(keys.getByRole("cell", { name: keyName })).toHaveCount(0);
});

test("AI keys: an agent reads everything and sees no credential", async ({ page }) => {
  const keyName = `e2e agent ${Date.now()}`;
  const secrets = process.env.E2E_SECRETS ?? "/run/secrets";
  const arrKey = readFileSync(`${secrets}/arr_key`, "utf8").trim();
  await signIn(page);
  await page.goto("/settings/access");
  await page.getByRole("button", { name: "Create AI key", exact: true }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Name").fill(keyName);
  await dialog.getByRole("button", { name: "Create AI key" }).click();
  await expect(dialog).toContainText("Your new AI key");
  const key = await dialog.getByRole("textbox").inputValue();
  expect(key).toMatch(/^pdai_\d+_[0-9a-f]{64}$/);
  await dialog.getByRole("button", { name: "I saved it" }).click();
  const keys = page.getByRole("table", { name: "AI keys" });
  await expect(keys.getByRole("cell", { name: keyName })).toBeVisible();

  // Without the browser's session, as an agent would call it.
  const agent = await request.newContext({ ignoreHTTPSErrors: true });
  const get = (path: string) =>
    agent.get(new URL(path, page.url()).href, {
      headers: { Authorization: `Bearer ${key}` },
    });
  const index = await get("/api/v1/ai");
  expect(index.status()).toBe(200);
  const paths: string[] = (await index.json()).endpoints.map((e: { path: string }) => e.path);
  expect(paths.length).toBeGreaterThan(30);
  // Endpoints that need a query to mean anything get one.
  const QUERY: Record<string, string> = {
    "/release-filter/explain": "?title=Movie.2020.1080p.WEB-DL-GRP",
    "/tvdb-suggestions": "?instance_id=2",
    "/tmdb-suggestions": "?instance_id=1",
    "/titles/match": "?instance=1&release=Der.Pate.1972.German.1080p.BluRay-GRP",
    "/items/loops": "?instance=1",
  };
  // Instance 1 is Radarr, 2 is Sonarr: Sonarr-only endpoints get 2.
  for (const path of paths.map((p) => p.replace("{id}", p.includes("/sonarr/") ? "2" : "1"))) {
    const query = Object.entries(QUERY).find(([end]) => path.endsWith(end))?.[1] ?? "";
    const r = await get(path + query);
    // Live reads from the *arr and records that do not exist are the only non-200s, and two
    // features this stack may not have set up: the title match test while language titles are
    // off (409), and the index sync preview before sync has an address (400) or while off (409).
    const allowed = path.endsWith("/titles/match")
      ? [200, 409]
      : path.endsWith("/indexer-sync/preview")
        ? [200, 400, 409, 502]
        : [200, 404, 502];
    expect(allowed, path).toContain(r.status());
    const body = await r.text();
    for (const secret of [arrKey, password, key]) expect(body, path).not.toContain(secret);
  }
  const overview = await (await get("/api/v1/ai/overview")).json();
  expect(overview.instances.length).toBeGreaterThan(0);
  expect(overview.instances[0].api_key_set).toBe(true);
  // The key opens nothing outside /ai, and writes nothing inside it.
  const instances = await agent.get(new URL("/api/v1/instances", page.url()).href, {
    headers: { Authorization: `Bearer ${key}`, "X-Api-Key": key },
  });
  expect(instances.status()).toBe(401);
  // With its own origin, so the origin guard lets it through to the route, which refuses it.
  const write = await agent.post(new URL("/api/v1/ai/overview", page.url()).href, {
    headers: {
      Authorization: `Bearer ${key}`,
      "Content-Type": "application/json",
      Origin: new URL(page.url()).origin,
    },
    data: {},
  });
  expect(write.status()).toBe(405);
  await agent.dispose();

  await keys
    .getByRole("row", { name: new RegExp(keyName) })
    .getByRole("button", { name: "Revoke" })
    .click();
  await page
    .getByRole("alertdialog")
    .getByRole("button", { name: /Revoke/ })
    .click();
  await expect(keys.getByRole("cell", { name: keyName })).toHaveCount(0);
  const revoked = await page.request.get("/api/v1/ai", {
    headers: { Authorization: `Bearer ${key}` },
  });
  expect(revoked.status()).toBe(401);
});

test("targets: validation, create, edit and delete", async ({ page }) => {
  const name = `e2e target ${Date.now()}`;
  await signIn(page);
  await page.goto("/targets");
  // The header's link; an empty list offers the same one again.
  await page.getByRole("link", { name: "New target" }).first().click();
  // A name in use is refused, and the form keeps what was typed.
  await page.getByLabel("Name").fill("German household");
  await page.getByRole("button", { name: "Create target" }).click();
  await expect(page.getByRole("main").getByText("A target with this name exists.")).toBeVisible();
  await expect(page).toHaveURL(/targets\/new/);
  await page.getByLabel("Name").fill(name);
  await page
    .getByRole("region", { name: "Alternative 1" })
    .getByRole("combobox", { name: "Audio languages" })
    .click();
  await page.keyboard.type("french");
  await page.keyboard.press("Enter");
  // Enter picks the language; it never submits the form.
  await expect(page).toHaveURL(/targets\/new/);
  await page.getByRole("button", { name: "Create target" }).click();
  await expect(page).toHaveURL(/targets\/\d+/);
  await expect(page.getByText(`Saved “${name}”.`)).toBeVisible();
  await page.getByRole("button", { name: "Delete" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Delete target" }).click();
  await expect(page).toHaveURL(/\/targets$/);
  await expect(page.getByText(name)).toHaveCount(0);
  // The deleted target's address is gone from the history too.
  await page.goBack();
  await expect(page).not.toHaveURL(/\/targets\/\d+/);
});

test("targets: Tab leaves a language field for the next control", async ({ page }) => {
  await signIn(page);
  await page.goto("/targets/new");
  const alt = page.getByRole("region", { name: "Alternative 1" });
  await alt.getByRole("combobox", { name: "Audio languages" }).focus();
  await expect(alt.getByRole("listbox", { name: "Audio languages" })).toBeVisible();
  // The open list scrolls, and a scroll box gets a Tab stop that the input's blur then hides.
  await page.keyboard.press("Tab");
  await expect(alt.getByRole("checkbox", { name: "Require subtitles" })).toBeFocused();
});

test("an edited target asks before a link leaves it", async ({ page }) => {
  await signIn(page);
  await page.goto("/targets");
  await page.getByRole("main").getByRole("link", { name: "German household" }).click();
  const name = page.getByLabel("Name");
  await name.fill(`${await name.inputValue()} (edited)`);
  // The app asks in its own dialog, not the browser's.
  await navTo(page, "Findings");
  const ask = page.getByRole("alertdialog");
  await expect(ask).toContainText("Leave without saving");
  await ask.getByRole("button", { name: "Stay" }).click();
  await expect(page).toHaveURL(/\/targets\/\d+$/);
  await expect(name).toHaveValue(/\(edited\)$/);
  // Going anyway discards the edit.
  await navTo(page, "Findings");
  await page.getByRole("alertdialog").getByRole("button", { name: "Leave" }).click();
  await expect(page).toHaveURL(/\/findings/);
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
  await expect(page.getByText(/^Scan started for /)).toBeVisible();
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

test("findings: ignoring an item forever shows it as such, and unignoring restores it", async ({
  page,
}) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await signIn(page);
  await page.goto("/findings?q=matrix");
  const grid = page.getByRole("grid", { name: "Findings" });
  await grid.getByRole("link", { name: /The Matrix/ }).click();
  const drawer = page.getByRole("dialog", { name: /The Matrix/ });
  await drawer.getByRole("button", { name: "Ignore…" }).click();
  // "Forever" is the default.
  await page
    .getByRole("dialog", { name: "Ignore 1 item" })
    .getByRole("button", { name: "Ignore" })
    .click();
  await expect(drawer.getByText("Ignored until")).toBeVisible();
  await expect(drawer.getByText("forever", { exact: true })).toBeVisible();
  await drawer.getByRole("button", { name: "Unignore" }).click();
  await expect(drawer.getByRole("button", { name: "Ignore…" })).toBeVisible();
  await expect(drawer.getByText("Ignored until")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("findings: Back after closing a drawer returns to the page that opened it", async ({
  page,
}) => {
  await signIn(page);
  await page.goto("/activity");
  // An item of the newest hunt (each hunt also links its instance).
  await page
    .getByRole("list", { name: "Hunts" })
    .getByRole("list", { name: "Items" })
    .getByRole("link")
    .first()
    .click();
  await expect(page.getByRole("dialog")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await page.goBack();
  await expect(page).toHaveURL(/\/activity$/);

  // Opened from the list: Back closes it, and closing leaves nothing to come back to.
  await page.goto("/findings?q=matrix");
  await page
    .getByRole("grid", { name: "Findings" })
    .getByRole("link", { name: /The Matrix/ })
    .click();
  await expect(page.getByRole("dialog")).toBeVisible();
  await page.goBack();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page).toHaveURL(/\/findings\?q=matrix$/);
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

test("indexers: add one, link it, sync it into the real Radarr, and clean up", async ({ page }) => {
  test.setTimeout(150_000);
  const arrKey = readFileSync(
    `${process.env.E2E_SECRETS ?? "/run/secrets"}/arr_key`,
    "utf8",
  ).trim();
  const radarrEntries = async () => {
    const r = await page.request.get("http://radarr:7878/api/v3/indexer", {
      headers: { "X-Api-Key": arrKey },
    });
    return ((await r.json()) as { name: string }[]).map((e) => e.name);
  };
  await signIn(page);
  await navTo(page, "Indexers", true);
  await expect(page.getByRole("heading", { name: "Indexers" })).toBeVisible();
  await page.getByRole("button", { name: "Add indexer" }).first().click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Name").fill("ui indexer");
  await dialog.getByLabel("Protocol").selectOption("torrent");
  await dialog.getByLabel("Indexer address").fill("http://indexer:8080/ok");
  await dialog.getByLabel("Allow plain HTTP").check();
  await dialog.getByLabel("Indexer API key").fill("UPSTREAMKEY-ui");
  await expect(dialog.getByLabel("Indexer API key")).toHaveAttribute("type", "password");
  await dialog.getByRole("button", { name: "Test indexer" }).click();
  await expect(dialog.getByText(/Works · /)).toBeVisible();
  await dialog.getByRole("button", { name: "Save" }).click();
  const list = page.getByRole("list", { name: "Indexer list" });
  await expect(list).toContainText("ui indexer");
  await expect(page.locator("body")).not.toContainText("UPSTREAMKEY-ui");

  await page.getByRole("button", { name: "Instances for ui indexer" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Link radarr" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Save" }).click();
  await expect(page.getByRole("dialog").getByRole("button", { name: "Edit radarr" })).toBeVisible();
  await page.keyboard.press("Escape");

  await navTo(page, "Index sync");
  const card = page.getByLabel("Index sync for radarr");
  await card.getByLabel("Sync level").selectOption("full");
  await card.getByLabel(/Address of predatarr/).fill("http://predatarr:9797");
  await card.getByRole("button", { name: "Save settings" }).click();
  await expect(card.getByText("Saved")).toBeVisible();
  await card.getByRole("button", { name: "Preview changes for radarr" }).click();
  await expect(card.getByRole("table", { name: "Planned changes" })).toContainText(
    "Torrent indexers (predatarr)",
  );
  await card.getByRole("button", { name: "Sync now for radarr" }).click();
  await expect(card.getByText(/Added \d/)).toBeVisible({ timeout: 60_000 });
  await expect(card.getByRole("table", { name: "Indexers linked to radarr" })).toContainText(
    /Entry #\d+/,
  );
  await expect.poll(radarrEntries).toContain("Torrent indexers (predatarr)");

  // The key is shown once, after a confirmation.
  await card.getByRole("button", { name: "Rotate key of radarr" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Rotate key" }).click();
  await expect(card.getByText("New key (shown once)")).toBeVisible();

  // Cleaning up: deleting the only linked indexer and syncing removes the shared entry.
  await navTo(page, "Indexers", true);
  await page.getByRole("button", { name: "Delete ui indexer" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Delete indexer" }).click();
  await expect(page.getByRole("list", { name: "Indexer list" })).toHaveCount(0);
  await navTo(page, "Index sync");
  await page.getByRole("button", { name: "Sync now for radarr" }).click();
  await expect
    .poll(radarrEntries, { timeout: 60_000 })
    .not.toContain("Torrent indexers (predatarr)");
});

test("sign out ends the session", async ({ page }) => {
  await signIn(page);
  await page.getByRole("button", { name: "Sign out" }).click();
  await expect(page.getByRole("button", { name: "Sign in", exact: true })).toBeVisible();
  await page.goto("/findings");
  await expect(page.getByRole("button", { name: "Sign in", exact: true })).toBeVisible();
});
