import { readFileSync } from "node:fs";
import { expect, test, type Page } from "@playwright/test";

// The NZB Library's folders with a real browser's drag and drop against the real server. Only the one
// entry is stood in for: saving a real one needs a news server (tests/nzb_library_api.rs has that).
// Run through compose.test.yaml (`ui` service).

const password = readFileSync(
  `${process.env.E2E_SECRETS ?? "/run/secrets"}/admin_password`,
  "utf8",
).trim();

const RELEASE = "E2E.Release.2020.1080p";

/** One saved entry, wherever the page moves it. */
async function standInEntry(page: Page) {
  let folder = 1;
  const moves: number[] = [];
  const entry = () => ({
    id: 77,
    name: RELEASE,
    indexer: "e2e",
    files: 1,
    posted_bytes: 1000,
    nzb_bytes: 10,
    saved_at: 1_800_000_000,
    last_played_at: null,
    folder_id: folder,
    poster_version: null,
  });
  await page.route(/\/api\/v1\/nzb-library$/, (route) => route.fulfill({ json: [entry()] }));
  await page.route(/\/api\/v1\/nzb-library\/move$/, async (route) => {
    const body = route.request().postDataJSON() as { entries: number[]; target: number };
    // A folder's move goes to the real server.
    if (body.entries.length === 0) return route.fallback();
    folder = body.target;
    moves.push(folder);
    await route.fulfill({ status: 204 });
  });
  return moves;
}

const tree = (page: Page) => page.getByRole("complementary", { name: "Folders" });
const node = (page: Page, name: string) => tree(page).locator(`[data-folder="${name}"]`);
const row = (page: Page) => page.getByRole("row", { name: new RegExp(RELEASE) });

async function newFolder(page: Page, name: string) {
  await tree(page).getByRole("button", { name: "New folder" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("textbox", { name: "Name" }).fill(name);
  await dialog.getByRole("button", { name: "Create folder" }).click();
  await expect(node(page, name)).toBeVisible();
}

/** Picks an action of the folder that is open. */
async function folderOption(page: Page, name: string) {
  await page.getByRole("button", { name: "Folder options" }).click();
  await page.getByRole("menuitem", { name }).click();
}

async function subfolder(page: Page, inside: string, name: string) {
  await node(page, inside).getByRole("link").click();
  await page.getByRole("button", { name: "New subfolder" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("textbox", { name: "Name" }).fill(name);
  await dialog.getByRole("button", { name: "Create folder" }).click();
  await expect(node(page, name)).toBeVisible();
}

// A 1x1 red PNG.
const PNG = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==",
  "base64",
);

test("NZBs and folders move by dragging, and folders take icons and images", async ({ page }) => {
  const moves = await standInEntry(page);
  const failures: string[] = [];
  page.on("console", (m) => {
    if (m.type() === "error") failures.push(m.text());
  });

  await page.goto("/nzb-library");
  await page.getByLabel("Username").fill("admin");
  await page.getByLabel("Password").fill(password);
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  await expect(row(page)).toBeVisible();

  await newFolder(page, "Alpha");
  await newFolder(page, "Beta");

  // An entry onto a folder of the list.
  await row(page).dragTo(node(page, "Alpha"));
  await expect(row(page)).toHaveCount(0);
  expect(moves).toHaveLength(1);

  // A folder into another, then four levels and no further.
  await node(page, "Beta").dragTo(node(page, "Alpha"));
  await expect(tree(page).locator("ul ul").locator('[data-folder="Beta"]')).toBeVisible();
  await subfolder(page, "Beta", "Gamma");
  await subfolder(page, "Gamma", "Delta");
  await node(page, "Delta").getByRole("link").click();
  await expect(page.getByRole("button", { name: "New subfolder" })).toBeDisabled();
  await newFolder(page, "Loose");
  await node(page, "Loose").dragTo(node(page, "Delta"));
  await expect(tree(page).locator("ul ul").locator('[data-folder="Loose"]')).toHaveCount(0);
  await node(page, "Loose").dragTo(node(page, "Gamma"));
  await expect(tree(page).locator("ul ul").locator('[data-folder="Loose"]')).toBeVisible();

  // Up the hierarchy: from the deepest folder onto a step of its path, the entry too.
  await node(page, "Alpha").getByRole("link").click();
  await expect(row(page)).toBeVisible();
  await row(page).dragTo(node(page, "Beta"));
  await node(page, "Beta").getByRole("link").click();
  await expect(row(page)).toBeVisible();
  await row(page).dragTo(
    page.getByRole("navigation", { name: "Folder path" }).getByRole("link", { name: "Alpha" }),
  );
  await expect(row(page)).toHaveCount(0);
  expect(moves).toHaveLength(3);

  // Out to the top level, through the target that shows during the drag. It only exists then, so
  // the mouse goes by hand.
  const from = await node(page, "Loose").boundingBox();
  if (!from) throw new Error("no folder to drag");
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
  await page.mouse.down();
  await page.mouse.move(from.x + from.width / 2 + 8, from.y + from.height / 2 + 8);
  const top = tree(page).getByText("Top level", { exact: true });
  await expect(top).toBeVisible();
  const to = await top.boundingBox();
  if (!to) throw new Error("no top level");
  await page.mouse.move(to.x + to.width / 2, to.y + to.height / 2, { steps: 4 });
  await page.mouse.up();
  await expect(tree(page).locator("ul ul").locator('[data-folder="Loose"]')).toHaveCount(0);
  await expect(node(page, "Loose")).toBeVisible();

  // An icon of the library, in its own chunk.
  await node(page, "Loose").getByRole("link").click();
  await folderOption(page, "Change icon…");
  let dialog = page.getByRole("dialog");
  await dialog.getByRole("searchbox", { name: "Search icons" }).fill("clapperboard");
  await dialog.getByRole("button", { name: "clapperboard", exact: true }).click();
  await expect(dialog).toHaveCount(0);
  await expect(node(page, "Loose").locator("svg.lucide-clapperboard")).toBeVisible();

  // An uploaded image, past the content security policy.
  await folderOption(page, "Change icon…");
  dialog = page.getByRole("dialog");
  await dialog.getByLabel("Upload image").setInputFiles({
    name: "red.png",
    mimeType: "image/png",
    buffer: PNG,
  });
  await expect(dialog).toHaveCount(0);
  const image = node(page, "Loose").locator("img");
  await expect(image).toBeVisible();
  await expect.poll(() => image.evaluate((el: HTMLImageElement) => el.naturalWidth)).toBe(1);

  // A large photo shrinks in the browser. A real one: 2000 x 2000 of noise from a canvas.
  await folderOption(page, "Change icon…");
  dialog = page.getByRole("dialog");
  const large = await page.evaluate(async () => {
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 2000;
    const context = canvas.getContext("2d");
    if (!context) throw new Error("no canvas");
    const noise = context.createImageData(2000, 2000);
    for (let i = 0; i < noise.data.length; i += 4) {
      noise.data[i] = Math.random() * 256;
      noise.data[i + 1] = Math.random() * 256;
      noise.data[i + 2] = Math.random() * 256;
      noise.data[i + 3] = 255;
    }
    context.putImageData(noise, 0, 0);
    const blob = await new Promise<Blob | null>((done) => canvas.toBlob(done, "image/png"));
    if (!blob) throw new Error("no blob");
    const bytes = new Uint8Array(await blob.arrayBuffer());
    let text = "";
    for (let i = 0; i < bytes.length; i += 32768) {
      text += String.fromCharCode(...bytes.subarray(i, i + 32768));
    }
    return btoa(text);
  });
  const buffer = Buffer.from(large, "base64");
  expect(buffer.length).toBeGreaterThan(1024 * 1024);
  await dialog.getByLabel("Upload image").setInputFiles({
    name: "photo.png",
    mimeType: "image/png",
    buffer,
  });
  await expect(dialog).toHaveCount(0);
  await expect
    .poll(() =>
      node(page, "Loose")
        .locator("img")
        .evaluate((el: HTMLImageElement) => el.naturalWidth),
    )
    .toBe(256);

  // Deleting a folder with folders inside it leaves the tree without them.
  await node(page, "Alpha").getByRole("link").click();
  await folderOption(page, "Delete folder…");
  await page.getByRole("alertdialog").getByRole("button", { name: "Delete" }).click();
  await expect(node(page, "Alpha")).toHaveCount(0);
  await expect(node(page, "Delta")).toHaveCount(0);
  await expect(node(page, "Unsorted")).toBeVisible();

  expect(failures.filter((f) => !/\b4\d\d\b/.test(f))).toEqual([]);
});
