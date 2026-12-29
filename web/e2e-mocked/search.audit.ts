import { readFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DIST, layoutProblems, mount, NOW, overflow, setTheme, type Overrides } from "./harness";
import { fake } from "./synth";

// Manual search with a search in it (the generic audits only see the empty page): the start, the
// results and the filters, on two phones and on a desktop. A phone gets each release as a card
// with everything about it in view, since a table of a dozen columns cannot be read by scrolling
// it sideways; a desktop keeps the table.

const TITLES = [
  "The.Quick.Brown.Fox.Jumps.Over.The.Lazy.Dog.2020.German.DL.2160p.UHD.BluRay.HDR.HEVC.Remux-GROUP",
  "Serie.Name.S01E02.German.DL.1080p.WEB.h264-TEAMX",
  "Ein sehr langer deutscher Filmtitel mit Umlauten äöü 2019 1080p BluRay x264",
  "Short.2021.720p-GRP",
  "Averyveryverylongreleasenamewithoutanyseparatorsatallthatcouldbreakacardonaphone2020",
];

function release(i: number) {
  const torrent = i % 3 === 2;
  return {
    id: i + 1,
    indexer_id: torrent ? 2 : 1,
    indexer: torrent ? "Tracker With A Long Name" : "NZBs",
    protocol: torrent ? "torrent" : "usenet",
    title: TITLES[i % TITLES.length],
    size: 1_500_000_000 + i * 3_700_000_000,
    published: NOW - 3600 * (1 + i * 30),
    categories: [2040],
    category: i % 2 ? "tv" : "movies",
    seeders: torrent ? 120 + i : null,
    peers: torrent ? 4 : null,
    grabs: i % 4 === 3 ? null : 7 * (i + 1),
    files: 42,
    passworded: i === 3 ? true : null,
    info_url: "https://example.test/details/1",
    magnet_url: torrent ? "magnet:?xt=urn:btih:abc" : null,
    freeleech: torrent && i % 2 === 0,
    download_factor: null,
    upload_factor: torrent ? 2 : null,
    min_ratio: torrent ? 1 : null,
    min_seed_time: torrent ? 86_400 * 3 : null,
    tags: torrent ? ["internal"] : [],
    download: `/api/v1/search/download/1/t${i}`,
    parsed: {
      resolution: [2160, 1080, 1080, 720, null][i % 5],
      source: ["remux", "web-dl", "bluray", null, null][i % 5],
      codec: ["h265", "h264", "h264", null, null][i % 5],
      audio: i % 5 === 0 ? "truehd" : null,
      hdr: i % 5 === 0 ? "hdr10" : null,
      group: ["GROUP", "TEAMX", null, "GRP", null][i % 5],
      year: 2020,
      season: i % 5 === 1 ? 1 : null,
      episode: i % 5 === 1 ? 2 : null,
      season_pack: false,
      languages: i % 5 < 2 ? ["german", "english"] : [],
      flags: i % 5 < 2 ? ["dl"] : [],
    },
    copies:
      i === 0 ? [{ indexer_id: 3, indexer: "Other", download: "/api/v1/search/download/3/x" }] : [],
    watched: i === 1,
    images: pictures(i),
  };
}

/** The pictures in a release's NZB (spec §8.8): cached, loading, failed, none, never asked for. */
function pictures(i: number) {
  const base = { key: `k${i}`, done: null, total: null, error: null, images: [] as unknown[] };
  const picture = (id: number) => ({ id, url: `/api/v1/search/images/${id}`, bytes: 9000 });
  if (i === 0) return { ...base, state: "done", images: [1, 2, 3].map(picture) };
  if (i === 1) return { ...base, state: "loading", done: 1, total: 4 };
  if (i === 3) return { ...base, state: "failed", error: "no_provider" };
  if (i === 4) return { ...base, state: "done" };
  return null;
}

const facet = (value: string, label: string, count: number) => ({ value, label, count });

function overrides(): Overrides {
  const [first] = fake<Record<string, unknown>[]>("GET", "/indexers");
  const indexers = ["NZBs", "Tracker With A Long Name", "Other"].map((name, i) => ({
    ...first,
    id: i + 1,
    name,
    enabled: true,
    protocol: i === 1 ? "torrent" : "usenet",
  }));
  const progress = indexers.map((ix, i) => ({
    id: ix.id,
    name: ix.name,
    protocol: ix.protocol,
    state: i === 2 ? "failed" : "done",
    origin: i === 0 ? "hit" : "miss",
    error: i === 2 ? "timeout" : null,
    pages: 3,
    releases: i === 2 ? 0 : 60,
    reported_total: 60,
    more: false,
    ms: 1200,
  }));
  const releases = Array.from({ length: 12 }, (_, i) => release(i));
  return {
    "GET /indexers": indexers,
    "POST /search": { id: "ab12" },
    "GET /search/{id}": {
      id: "ab12",
      state: "done",
      started: NOW - 10,
      finished: NOW - 5,
      total: 120,
      cache_only: false,
      indexers: progress,
    },
    "POST /search/{id}/releases": {
      total: 120,
      matched: 120,
      offset: 0,
      limit: 50,
      releases,
      facets: {
        indexers: [facet("1", "NZBs", 60), facet("2", "Tracker With A Long Name", 60)],
        protocols: [facet("usenet", "Usenet", 60), facet("torrent", "Torrent", 60)],
        resolutions: [facet("2160", "2160p", 24), facet("1080", "1080p", 48)],
        sources: [facet("remux", "Remux", 24), facet("web-dl", "WEB-DL", 24)],
        codecs: [facet("h265", "H.265", 24), facet("h264", "H.264", 48)],
        audios: [facet("truehd", "TrueHD", 24)],
        hdrs: [facet("hdr10", "HDR10", 24)],
        categories: [facet("movies", "Movies", 60), facet("tv", "TV", 60)],
        languages: [facet("german", "German", 48), facet("english", "English", 48)],
        groups: Array.from({ length: 14 }, (_, i) => facet(`G${i}`, `GROUP${i}`, 14 - i)),
        tags: [facet("internal", "internal", 40)],
      },
    },
    "DELETE /search/{id}": { __status: 204 },
    "POST /search/images/state": { releases: [pictures(1)] },
    "POST /search/images": (req: { body: unknown }) => ({
      releases: (req.body as { releases: unknown[] }).releases.map((_, i) => ({
        ...pictures(1),
        key: `new${i}`,
        state: "queued",
      })),
    }),
  };
}

/** The pictures themselves: an icon of the app stands in for every one. */
async function servePictures(page: Page) {
  const png = readFileSync(join(DIST, "icon-512.png"));
  await page.route(/\/api\/v1\/search\/images\/\d+$/, (route) =>
    route.fulfill({ body: png, contentType: "image/png" }),
  );
}

const SIZES = [
  ["phone", { width: 390, height: 844 }],
  ["small phone", { width: 320, height: 640 }],
  ["desktop", { width: 1280, height: 800 }],
] as const;

const shot = (page: Page, name: string, fullPage = true) =>
  page.screenshot({ path: `${process.env.SHOTS ?? "/tmp"}/search-${name}.png`, fullPage });

async function clean(page: Page, phone: boolean, problems: string[]) {
  await page.waitForTimeout(250);
  expect(await overflow(page)).toBeLessThanOrEqual(0);
  expect(await layoutProblems(page, phone)).toEqual([]);
  expect(problems.filter((p) => !/Failed to load resource|The user aborted/.test(p))).toEqual([]);
}

for (const [name, size] of SIZES) {
  const phone = size.width < 640;
  for (const theme of ["light", "dark"] as const) {
    test.describe(`manual search, ${name}, ${theme}`, () => {
      if (phone) test.use({ hasTouch: true, isMobile: true, viewport: size });
      test("a search from the start to its filters", async ({ page }) => {
        const tag = `${name.replace(" ", "-")}-${theme}`;
        await page.setViewportSize(size);
        await setTheme(page, theme);
        const m = await mount(page, overrides());
        await servePictures(page);
        await page.goto("/indexers/search");
        const form = page.getByRole("search", { name: "Manual search" });
        const box = form.getByRole("searchbox");
        await expect(box).toBeVisible();
        await clean(page, phone, m.problems);
        await shot(page, `${tag}-1-start`);

        await box.fill("quick brown fox");
        await box.press("Enter");
        const table = page.getByRole("table", { name: "Search results" });
        await expect(table).toBeVisible();
        await clean(page, phone, m.problems);
        await shot(page, `${tag}-2-results`);
        await page.waitForFunction(() => document.fonts.status === "loaded");
        const first = table.getByRole("row").filter({ hasText: "Serie.Name" }).first();
        const play = first.getByRole("button", { name: / to this server$/ });
        const sort = page.getByRole("button", { name: /^Sort: Age/ });
        if (phone) {
          // A card: the title, its facts and its buttons are all inside the screen's width, the
          // buttons under the title, and nothing in the list scrolls sideways.
          const [row, title, act] = await Promise.all([
            first.boundingBox(),
            first.getByRole("rowheader").boundingBox(),
            play.boundingBox(),
          ]);
          expect(row!.x).toBeGreaterThanOrEqual(0);
          expect(row!.x + row!.width).toBeLessThanOrEqual(size.width);
          expect(act!.y).toBeGreaterThan(title!.y + title!.height - 1);
          expect(act!.x + act!.width).toBeLessThanOrEqual(size.width);
          expect(Math.min(act!.width, act!.height)).toBeGreaterThanOrEqual(44);
          await expect(play.getByText("Download")).toBeVisible();
          // A card's actions share one row, on the narrowest phone too.
          const tops = await first
            .locator("td:last-child")
            .locator("a, button")
            .evaluateAll((els) => els.map((e) => Math.round(e.getBoundingClientRect().top)));
          expect(new Set(tops).size, `actions at ${tops.join(", ")}`).toBe(1);
          await expect(first.getByText("1080p", { exact: true })).toBeVisible();
          await expect(first.getByText("TEAMX", { exact: true })).toBeVisible();
          expect(
            await table.evaluate((t) => {
              const box = t.parentElement!;
              return box.scrollWidth - box.clientWidth;
            }),
          ).toBeLessThanOrEqual(0);
          // The headers are gone with the columns; the menu sorts instead.
          await expect(table.getByRole("columnheader")).toHaveCount(0);
          await sort.click();
          await page.getByRole("menuitemradio", { name: "Size" }).click();
          await expect(page.getByRole("button", { name: /^Sort: Size/ })).toBeVisible();
          // One line of progress; who answered what is a press away.
          const asked = page.getByRole("list", { name: "Indexers asked" });
          await expect(asked).toBeHidden();
          await page.getByRole("button", { name: /^Indexers, 1 failed/ }).click();
          await expect(asked).toBeVisible();
          await clean(page, phone, m.problems);
          await page.getByRole("button", { name: /^Indexers, 1 failed/ }).click();
        } else {
          await expect(table.getByRole("columnheader", { name: /^Size/ })).toBeVisible();
          await expect(sort).toBeHidden();
          await expect(page.getByRole("list", { name: "Indexers asked" })).toBeVisible();
          await expect(play.getByText("Download")).toBeHidden();
          // No row is taller than its title needs: badges stacked in a column that had scrolled
          // out of view once doubled some.
          const slack = await table.evaluate((t) =>
            Math.max(
              ...[...t.tBodies[0]!.rows].map((r) => {
                const words = document.createRange();
                words.selectNodeContents(r.cells[0]!);
                return r.getBoundingClientRect().height - words.getBoundingClientRect().height;
              }),
            ),
          );
          expect(slack).toBeLessThan(60);
          // The rows scroll under the headings: a see-through one showed them.
          const clear = await table
            .getByRole("columnheader")
            .evaluateAll((ths) =>
              ths.map((t) => getComputedStyle(t).backgroundColor).filter((c) => /, 0\)$/.test(c)),
            );
          expect(clear).toEqual([]);
          await table.evaluate((t) => t.parentElement!.scrollTo(0, 120));
          await shot(page, `${tag}-6-scrolled`, false);
          await table.evaluate((t) => t.parentElement!.scrollTo(0, 0));
        }

        // The pictures in the NZB under the release's name, inside the card on a phone, and one
        // large in a dialog. The other states read as words.
        const fox = table.getByRole("row").filter({ hasText: "The.Quick.Brown.Fox" }).first();
        const thumbs = fox.getByRole("button", { name: /^Show picture \d of 3$/ });
        await expect(thumbs).toHaveCount(3);
        await expect
          .poll(() =>
            fox
              .locator("img")
              .evaluateAll((is) => is.map((i) => (i as HTMLImageElement).naturalWidth)),
          )
          .toEqual([512, 512, 512]);
        const strip = await fox.getByRole("list", { name: "Pictures" }).boundingBox();
        expect(strip!.x + strip!.width).toBeLessThanOrEqual(size.width);
        await expect(table.getByText("Loading pictures… 1 of 4").first()).toBeVisible();
        await expect(
          table.getByText(/^Pictures not loaded: Set up a Usenet provider/).first(),
        ).toBeVisible();
        await expect(table.getByText("No pictures in this NZB.").first()).toBeVisible();
        await thumbs.nth(1).click();
        const dialog = page.getByRole("dialog", { name: "Picture 2 of 3" });
        await expect(dialog).toBeVisible();
        await expect(dialog.getByRole("img", { name: "Picture 2 of 3" })).toBeVisible();
        // The release name wraps: unbroken it once pushed Next out of the dialog.
        const [frame, next] = await Promise.all([
          dialog.boundingBox(),
          dialog.getByRole("button", { name: "Next" }).boundingBox(),
        ]);
        expect(next!.x + next!.width).toBeLessThanOrEqual(frame!.x + frame!.width);
        await clean(page, phone, m.problems);
        await shot(page, `${tag}-4-picture`, false);
        await page.keyboard.press("Escape");
        await expect(dialog).toBeHidden();

        // Choosing releases: the box before a name, the bar above the list.
        const bar = page.getByRole("group", { name: "Chosen releases" });
        await expect(bar.getByRole("checkbox", { name: "Choose all on this page" })).toBeVisible();
        const top = () => table.evaluate((t) => t.getBoundingClientRect().top + scrollY);
        const before = await top();
        await table
          .getByRole("checkbox", { name: /^Choose Serie\.Name/ })
          .first()
          .check();
        await table
          .getByRole("checkbox", { name: /^Choose Short\.2021/ })
          .first()
          .check();
        await expect(bar.getByText("2 releases chosen")).toBeVisible();
        // On a desktop the bar has room for its buttons from the start, so nothing moves.
        if (!phone) expect(Math.abs((await top()) - before)).toBeLessThanOrEqual(1);
        await clean(page, phone, m.problems);
        await shot(page, `${tag}-5-chosen`);
        await bar.getByRole("button", { name: "Load pictures" }).click();
        await expect(bar.getByText(/chosen/)).toBeHidden();
        expect(m.calls.filter((c) => c.path === "/search/images").at(-1)?.body).toEqual({
          releases: [
            { indexer: 1, token: "t1" },
            { indexer: 1, token: "t3" },
          ],
        });

        await page.getByRole("button", { name: /^Filters/ }).click();
        await expect(page.getByRole("group", { name: "Resolution" })).toBeVisible();
        await clean(page, phone, m.problems);
        await shot(page, `${tag}-3-filters`);
        // The size boxes and their unit are one line, and the note on seeders spans the panel
        // instead of standing in a column like a field.
        const panel = page.getByRole("complementary", { name: "Filters" });
        const sizeTops = await Promise.all(
          [
            panel.getByLabel("Size from"),
            panel.getByLabel("Size up to"),
            panel.getByLabel("Size unit"),
          ].map(async (l) => Math.round((await l.boundingBox())!.y)),
        );
        expect(Math.max(...sizeTops) - Math.min(...sizeTops)).toBeLessThanOrEqual(2);
        const note = await panel.getByText(/^Seeders hides releases/).boundingBox();
        const whole = await panel.boundingBox();
        expect(note!.width).toBeGreaterThan(whole!.width * 0.8);
        const done = page.getByRole("button", { name: "Show 120 releases" });
        if (phone) {
          await done.click();
          await expect(page.getByRole("group", { name: "Resolution" })).toBeHidden();
          await expect(table).toBeInViewport();
        } else {
          await expect(done).toBeHidden();
        }
      });
    });
  }
}
