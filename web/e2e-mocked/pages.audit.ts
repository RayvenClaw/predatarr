import { expect, type Page } from "@playwright/test";
import { audit } from "./scene";

// History, Streams, Targets, Titles, NZB library, Library and Instances, with checks for layout
// faults the generic audit cannot see (a table that scrolls on purpose hides cut-off buttons).
const phone = (p: Page) => (p.viewportSize()?.width ?? 0) < 640;

/** On a phone a table is a stack of cards; a number's label and value start where the others do. */
async function numbersAlignLeftOnPhone(p: Page) {
  if (!phone(p)) return;
  const aligns = await p
    .locator("table td[data-label]")
    .evaluateAll((cells) => cells.map((c) => getComputedStyle(c).textAlign));
  expect(aligns.length).toBeGreaterThan(0);
  expect(aligns.filter((a) => a === "right")).toEqual([]);
}

/** Every row's Delete button in view inside the table, with no sideways scrolling. */
async function nzbActionsInView(p: Page) {
  const table = p.getByRole("table", { name: "Saved NZB files" });
  await expect(table).toBeVisible();
  const wrap = await table.evaluate((t) => {
    const w = t.parentElement!;
    return { scroll: w.scrollWidth, client: w.clientWidth };
  });
  expect(wrap.scroll).toBeLessThanOrEqual(wrap.client + 1);
  // The release name is mono; its chips keep the page's font.
  const fonts = await table
    .locator("tbody th")
    .first()
    .evaluate((th) => [
      getComputedStyle(th.firstElementChild!).fontFamily,
      getComputedStyle(th.querySelector("[class*=chip]")!).fontFamily,
    ]);
  expect(fonts[0]).not.toEqual(fonts[1]);
}

/** Streams: on a phone no provider state chip sticks out of its card. */
async function streamsChipsInside(p: Page) {
  await numbersAlignLeftOnPhone(p);
  if (!phone(p)) return;
  const out = await p.getByRole("table", { name: "Provider connections" }).evaluate((t) => {
    const edge = t.getBoundingClientRect().right;
    return [...t.querySelectorAll("[class*=chip]")]
      .map((c) => c.getBoundingClientRect().right - edge)
      .filter((d) => d > 0.5);
  });
  expect(out).toEqual([]);
}

/** Library title: the original language's ghost buttons start their words where the value does. */
async function languageButtonsAligned(p: Page) {
  const change = p.getByRole("button", { name: /^(Change|Correct it)$/ });
  await expect(change).toBeVisible();
  const gap = await change.evaluate((b) => {
    const range = document.createRange();
    range.selectNodeContents(b);
    const text = [...range.getClientRects()].find((r) => r.width > 0)!;
    return text.left - b.closest("dd")!.getBoundingClientRect().left;
  });
  expect(Math.abs(gap)).toBeLessThanOrEqual(1.5);
}

/** Target editor: the three subtitle options of an alternative fill whole rows (3 or 1 across). */
async function subtitleOptionsFillRows(p: Page) {
  const tops = await p
    .getByLabel("SDH subtitles")
    .first()
    .evaluate((sel) => {
      const grid = sel.closest("[class*=subOptions]")!;
      return [...grid.children].map((c) => Math.round(c.getBoundingClientRect().top));
    });
  const perRow = new Map<number, number>();
  for (const t of tops) perRow.set(t, (perRow.get(t) ?? 0) + 1);
  expect(new Set(perRow.values()).size).toBe(1);
}

audit("pages", () => ({}), [
  { name: "history", route: "/history", expect: numbersAlignLeftOnPhone },
  { name: "streams", route: "/streams", expect: streamsChipsInside },
  { name: "targets", route: "/targets" },
  { name: "target", route: "/targets/1", expect: subtitleOptionsFillRows },
  { name: "target new", route: "/targets/new" },
  { name: "titles", route: "/titles", expect: numbersAlignLeftOnPhone },
  { name: "nzb library", route: "/nzb-library", expect: nzbActionsInView },
  { name: "library", route: "/library" },
  { name: "library title", route: "/library/1", expect: languageButtonsAligned },
  { name: "instances", route: "/instances" },
  { name: "instance", route: "/instances/1" },
  { name: "upcoming", route: "/upcoming" },
]);
