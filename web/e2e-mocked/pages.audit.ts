import { expect, type Page } from "@playwright/test";
import { audit } from "./scene";

// History, Streams, Targets, Titles, NZB library, Library, Instances, Upcoming, Settings › System
// and two Indexers pages, with checks for layout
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

/** Every disabled main or danger button reads at 4.5:1 or better against its own fill. */
async function disabledButtonsReadable(p: Page) {
  const ratios = await p.locator("button:disabled").evaluateAll((buttons) => {
    // Computed colours come as rgb()/rgba() or, for color-mix, color(srgb r g b) in 0–1.
    const rgb = (c: string) => {
      const n = c.match(/[\d.]+/g)!.map(Number);
      return c.startsWith("color(") ? n.slice(0, 3).map((x) => x * 255) : n.slice(0, 3);
    };
    const lum = (c: number[]) => {
      const [r, g, b] = c.map((v) => {
        const x = v / 255;
        return x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4;
      });
      return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;
    };
    return buttons
      .filter((b) => /primary|danger/.test(b.className))
      .map((b) => {
        const st = getComputedStyle(b);
        // A faded or gradient fill cannot be measured here: count it as failing.
        if (st.backgroundImage !== "none" || Number(st.opacity) < 1) return 0;
        const [a, c] = [lum(rgb(st.color)), lum(rgb(st.backgroundColor))];
        return (Math.max(a, c) + 0.05) / (Math.min(a, c) + 0.05);
      });
  });
  expect(ratios.length).toBeGreaterThan(0);
  expect(ratios.filter((r) => r < 4.5)).toEqual([]);
}

/** Library: no filter's chosen option is wider than its select shows. */
async function libraryFiltersFit(p: Page) {
  const cut = await p
    .getByRole("search", { name: "Library filters" })
    .locator("select")
    .evaluateAll((selects) => {
      const ctx = document.createElement("canvas").getContext("2d")!;
      return selects
        .map((el) => {
          const sel = el as HTMLSelectElement;
          const st = getComputedStyle(sel);
          ctx.font = `${st.fontWeight} ${st.fontSize} ${st.fontFamily}`;
          const room = sel.clientWidth - parseFloat(st.paddingLeft) - parseFloat(st.paddingRight);
          const text = sel.selectedOptions[0]?.text ?? "";
          return ctx.measureText(text).width > room ? text : "";
        })
        .filter(Boolean);
    });
  expect(cut).toEqual([]);
}

/** Target editor: the live preview card never ends inside its content; its results scroll. */
async function previewFits(p: Page) {
  await subtitleOptionsFillRows(p);
  if (phone(p)) return;
  const card = p.getByRole("region", { name: "Live preview" });
  const over = await card.evaluate((c) => c.scrollHeight - c.clientHeight);
  expect(over).toBeLessThanOrEqual(1);
  const body = card.getByRole("region", { name: "Preview results" });
  expect(await body.evaluate((b) => getComputedStyle(b).overflowY)).toBe("auto");
}

/** Instance: a held group's sentence keeps even lines; its button sits beside, not inside it. */
async function holdLinesEven(p: Page) {
  const list = p.getByRole("list", { name: "Blocked release groups" });
  await expect(list).toBeVisible();
  // Each row's sentence: the li's line boxes, less the button's own.
  const heights = await list.locator("li").evaluateAll((rows) =>
    rows.flatMap((li) => {
      const r = document.createRange();
      r.selectNodeContents(li);
      // Boxes of one line (text, <strong>, a time) differ by a pixel or two: merge them.
      const lines: number[] = [];
      const b = li.querySelector("button")!.getBoundingClientRect();
      const inButton = (x: DOMRect) =>
        x.left >= b.left - 1 &&
        x.right <= b.right + 1 &&
        x.top >= b.top - 1 &&
        x.bottom <= b.bottom + 1;
      const text = [...r.getClientRects()].filter((x) => x.height > 0 && !inButton(x));
      for (const t of text.map((x) => x.top).sort((a, b) => a - b))
        if (!lines.length || t - lines[lines.length - 1]! > 4) lines.push(t);
      return lines.slice(1).map((t, i) => t - lines[i]!);
    }),
  );
  expect(heights.length).toBeGreaterThan(0);
  expect(Math.max(...heights) - Math.min(...heights)).toBeLessThanOrEqual(2);
}

/** Upcoming on a phone: search on its own row, the filters folded behind a button and, open, the
 * two selects side by side and equal; the tab strip says it scrolls. */
async function upcomingPhoneRows(p: Page) {
  if (!phone(p)) return;
  // The filters sit behind a button on a phone.
  await p.getByRole("button", { name: "Filters" }).click();
  const search = await p.getByRole("searchbox", { name: "Search titles" }).boundingBox();
  const season = await p.getByRole("combobox", { name: "Season" }).boundingBox();
  const format = await p.getByRole("combobox", { name: "Format" }).boundingBox();
  expect(season!.y).toBeGreaterThan(search!.y + search!.height - 1);
  expect(Math.abs(season!.y - format!.y)).toBeLessThanOrEqual(1);
  expect(Math.abs(season!.width - format!.width)).toBeLessThanOrEqual(1);
  const tabs = p.getByRole("tablist").last();
  expect(await tabs.getAttribute("data-more")).toBe("end");
}

/** Settings › System: every fact's value starts at the same edge, across the card's lists. */
async function factsAligned(p: Page) {
  const lefts = await p
    .locator("dl dd")
    .evaluateAll((dds) => [...new Set(dds.map((d) => Math.round(d.getBoundingClientRect().left)))]);
  expect(lefts).toHaveLength(1);
}

/** The table in a card that should fit it at 1280 px, and a filter grid that fills one row. */
const fits = (card: string) => async (p: Page) => {
  if (phone(p)) return;
  const t = p.getByRole("region", { name: card }).getByRole("table");
  const over = await t.evaluate(
    (el) => el.parentElement!.scrollWidth - el.parentElement!.clientWidth,
  );
  expect(over).toBeLessThanOrEqual(1);
};

async function requestFiltersOneRow(p: Page) {
  if (phone(p)) return;
  const tops = await p
    .locator("[class*=filterGridLabelled] > *")
    .evaluateAll((els) => [...new Set(els.map((e) => Math.round(e.getBoundingClientRect().top)))]);
  expect(tops).toHaveLength(1);
}

/** Manual search: what to search as is a row of choices, not a select or a menu; the two menus
 * beside it are one kind of button at one size; the query box and its button share one row on
 * every width, the box with most of it. */
async function searchControlsMatch(p: Page) {
  const form = p.getByRole("search", { name: "Manual search" });
  await expect(form.getByRole("group", { name: "Search as" }).getByRole("radio")).toHaveCount(3);
  expect(await form.locator("select").count()).toBe(0);
  const looks = await form
    .getByRole("button", { name: /^(All indexers|All categories)/ })
    .evaluateAll((bs) =>
      bs.map((b) => {
        const st = getComputedStyle(b);
        return `${Math.round(b.getBoundingClientRect().height)} ${st.fontSize} ${st.fontWeight}`;
      }),
    );
  expect(new Set(looks).size).toBe(1);
  const [box, go, all] = await Promise.all([
    form.getByRole("searchbox").boundingBox(),
    form.getByRole("button", { name: "Show newest" }).boundingBox(),
    form.boundingBox(),
  ]);
  expect(Math.abs(box!.y - go!.y)).toBeLessThanOrEqual(1);
  expect(box!.width).toBeGreaterThan(all!.width * (phone(p) ? 0.75 : 0.6));
  // No paragraph of instructions above the box: they are folded under it.
  await expect(form.getByText("Search tips")).toBeVisible();
  await expect(p.getByText("Nothing is sent to Radarr or Sonarr")).toBeHidden();
}

/** Indexers list: each activity chart sits beside its words, not on a line of its own. */
async function chartBesideText(p: Page) {
  const pairs = await p.locator("[class*=week]").evaluateAll((weeks) =>
    weeks
      .filter((w) => w.querySelector("svg"))
      .map((w) => {
        const a = w.querySelector("svg")!.getBoundingClientRect();
        const b = w.lastElementChild!.getBoundingClientRect();
        return a.bottom > b.top && b.bottom > a.top;
      }),
  );
  expect(pairs.length).toBeGreaterThan(0);
  expect(pairs.filter((x) => !x)).toEqual([]);
}

/** Cache and health: an indexer's state chip right after its name. */
async function healthChipsByName(p: Page) {
  const gaps = await p
    .getByRole("region", { name: "Indexer health" })
    .locator("li")
    .evaluateAll((rows) =>
      rows.map((li) => {
        const name = li.querySelector("[class*=rowTitle]")!.getBoundingClientRect();
        const chip = li.querySelector("[class*=chip]")!.getBoundingClientRect();
        return Math.round(chip.left - name.right);
      }),
    );
  expect(gaps.length).toBeGreaterThan(0);
  expect(gaps.filter((g) => g < 0 || g > 24)).toEqual([]);
}

/** Settings › Connections at 1280 px: client and channel rows keep their buttons in view, and
 * the connection speed field is a column wide. */
async function connectionTablesFit(p: Page) {
  if (phone(p)) return;
  for (const name of ["Download clients", "Notification channels"]) {
    const over = await p
      .getByRole("table", { name })
      .evaluate((t) => t.parentElement!.scrollWidth - t.parentElement!.clientWidth);
    expect(over, name).toBeLessThanOrEqual(1);
  }
  const speed = await p.getByLabel("Speed of one connection (MB/s)").boundingBox();
  expect(speed!.width).toBeGreaterThan(14 * 16 + 1);
}

/** Watch: the notices, the steps card and the details box start their text at one edge. */
async function watchBoxesAligned(p: Page) {
  await expect(p.locator("details").first()).toBeVisible();
  const lefts = await p
    .locator("main p[class*=banner], main details[class*=panel], main section")
    .evaluateAll((els) =>
      els.map((el) => {
        const st = getComputedStyle(el);
        const r = el.getBoundingClientRect();
        return Math.round(r.left + parseFloat(st.borderLeftWidth) + parseFloat(st.paddingLeft));
      }),
    );
  expect(lefts.length).toBeGreaterThan(1);
  expect(new Set(lefts).size).toBe(1);
}

/** Discovery: a rule's Edit and Delete share a line, so Delete never wraps alone. */
async function ruleButtonsTogether(p: Page) {
  const edits = p.getByRole("button", { name: /^Edit / });
  await expect(edits.first()).toBeVisible();
  const n = await edits.count();
  for (let i = 0; i < n; i++) {
    const name = (await edits.nth(i).getAttribute("aria-label"))!.slice(5);
    const [a, b] = await Promise.all([
      edits.nth(i).boundingBox(),
      p.getByRole("button", { name: `Delete ${name}` }).boundingBox(),
    ]);
    expect(Math.abs(a!.y - b!.y), name).toBeLessThanOrEqual(1);
  }
}

audit("pages", () => ({}), [
  { name: "history", route: "/history", expect: numbersAlignLeftOnPhone },
  { name: "streams", route: "/streams", expect: streamsChipsInside },
  { name: "targets", route: "/targets" },
  { name: "target", route: "/targets/1", expect: previewFits },
  { name: "target new", route: "/targets/new" },
  {
    name: "titles",
    route: "/titles",
    expect: async (p) => {
      await numbersAlignLeftOnPhone(p);
      await disabledButtonsReadable(p);
    },
  },
  { name: "nzb library", route: "/nzb-library", expect: nzbActionsInView },
  { name: "library", route: "/library", expect: libraryFiltersFit },
  { name: "library title", route: "/library/1", expect: languageButtonsAligned },
  { name: "instances", route: "/instances" },
  { name: "instance", route: "/instances/1", expect: holdLinesEven },
  { name: "upcoming", route: "/upcoming", expect: upcomingPhoneRows },
  { name: "settings system", route: "/settings/system", expect: factsAligned },
  { name: "indexer stats", route: "/indexers/stats", expect: fits("Indexer comparison") },
  { name: "request log", route: "/indexers/requests", expect: requestFiltersOneRow },
  { name: "manual search", route: "/indexers/search", expect: searchControlsMatch },
  { name: "indexers", route: "/indexers", expect: chartBesideText },
  { name: "cache", route: "/indexers/cache", expect: healthChipsByName },
  { name: "connections", route: "/settings/connections", expect: connectionTablesFit },
  { name: "watch", route: "/watch/abc", expect: watchBoxesAligned },
  { name: "discovery", route: "/discovery", expect: ruleButtonsTogether },
]);
