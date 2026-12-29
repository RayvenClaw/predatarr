// What every script here needs first: find a release in the manual search, download it to the server
// and open it in the player. Nothing plays before it is on the server (docs/specs/streaming.md §46).

/** Search for `query` and press "Download to this server" on the release; answers its library entry. */
async function download(page, name, query = "Demo Film") {
  await page.goto("/indexers/search");
  await page.getByPlaceholder("Search your indexers").fill(query);
  await page.getByRole("button", { name: "Search" }).first().click();
  const button = page.getByRole("button", { name: new RegExp(`^Download ${name}.* to this server`) }).first();
  await button.waitFor({ timeout: 20000 });
  const added = page.waitForResponse((r) => r.request().method() === "POST" && r.url().endsWith("/api/v1/nzb-library"));
  await button.click();
  const { id } = await (await added).json();
  for (let i = 0; i < 300; i++) {
    const entry = (await (await page.context().request.get("/api/v1/nzb-library")).json()).find((e) => e.id === id);
    if (entry?.offline?.state === "done") return entry;
    if (entry?.offline?.state === "failed") throw new Error(`the download failed: ${entry.offline.error}`);
    await page.waitForTimeout(200);
  }
  throw new Error("the download did not finish");
}

/** Open an entry in the player; answers the id of its stream. */
async function open(page, entry) {
  const started = page.waitForResponse((r) => r.request().method() === "POST" && r.url().endsWith(`/nzb-library/${entry.id}/stream`));
  await page.goto(`/watch/library/${entry.id}`);
  const answer = await started;
  if (!answer.ok()) throw new Error(`the stream did not start: ${answer.status()} ${await answer.text()}`);
  return (await answer.json()).id;
}

async function watch(page, name, query) {
  return open(page, await download(page, name, query));
}

/** Leave by the page's own link, which ends the stream at once (a loaded page would keep it for a reload). */
async function stop(page) {
  await page.getByRole("link", { name: "Stop and go back" }).click();
  // An entry without a poster asks first.
  const without = page.getByRole("button", { name: "Stop without poster" });
  await Promise.race([without.click({ timeout: 20000 }).catch(() => {}), page.waitForURL(/\/nzb-library/, { timeout: 20000 })]);
  await page.waitForURL(/\/nzb-library/, { timeout: 20000 });
  await page.waitForTimeout(1500);
}

module.exports = { download, open, stop, watch };
