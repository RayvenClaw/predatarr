import { expect, test, type Locator, type Page } from "@playwright/test";
import { mount, overflow } from "./harness";
import { fake } from "./synth";

// Checks for the second 2026-11-11 visual round; each failed on the build before it.
const desktop = { width: 1280, height: 800 };
const phone = { width: 390, height: 844 };

async function open(page: Page, route: string, size = desktop) {
  await page.setViewportSize(size);
  await mount(page);
  await page.goto(route);
}

const spread = (xs: number[]) => Math.max(...xs) - Math.min(...xs);

/** How far a box's own text runs past its edges, in px. */
const spill = (l: Locator) => l.evaluate((el) => el.scrollWidth - el.clientWidth);

for (const [name, size] of [
  ["desktop", desktop],
  ["phone", phone],
] as const)
  test(`instance settings ${name}: the time zone button holds its label, clear of the field`, async ({
    page,
  }) => {
    await open(page, "/instances/1?tab=settings", size);
    const button = page.getByRole("button", { name: "Use this browser's time zone" });
    await expect(button).toBeVisible();
    expect(await spill(button)).toBeLessThanOrEqual(0);
    const field = page.getByRole("combobox", { name: "Your time zone" });
    const [b, f] = [(await button.boundingBox())!, (await field.boundingBox())!];
    const apart = b.x >= f.x + f.width || b.y >= f.y + f.height;
    expect(apart, "button beside or under the field").toBe(true);
    expect(await overflow(page)).toBeLessThanOrEqual(0);
  });

test("instance settings: a section's only card does not repeat the section's name", async ({
  page,
}) => {
  await open(page, "/instances/1?tab=settings");
  const section = page.getByRole("region", { name: "Release filter" });
  await expect(section).toBeVisible();
  const heights = await section
    .getByRole("heading", { name: "Release filter" })
    .evaluateAll((hs) => hs.map((h) => h.getBoundingClientRect().height));
  // The section's heading shows; the card's own is there for assistive technology only.
  expect(heights.filter((h) => h > 2)).toHaveLength(1);
});

test("instance settings: a card's title starts at the edge of what is under it", async ({
  page,
}) => {
  await open(page, "/instances/1?tab=settings");
  const group = page.getByRole("group", { name: "Schedule" });
  await expect(group).toBeVisible();
  const lefts = await group.evaluate((g) =>
    // Where the words start, not the boxes: the title used to carry padding of its own.
    [g.querySelector("h3")!, g.querySelector("p")!].map((e) => {
      const words = document.createRange();
      words.selectNodeContents(e);
      return words.getBoundingClientRect().left;
    }),
  );
  expect(spread(lefts)).toBeLessThanOrEqual(0.5);
});

test("instance settings: a lone switch's explanation has the row to itself", async ({ page }) => {
  await open(page, "/instances/1?tab=settings");
  const box = page.getByRole("checkbox", { name: "Leave out the group behind a loop" });
  await expect(box).toBeVisible();
  const width = await box.evaluate(
    (input) => input.parentElement!.nextElementSibling!.getBoundingClientRect().width,
  );
  expect(width).toBeGreaterThan(450);
});

test("instance: the third hunting meter takes the row, and All activity ends it", async ({
  page,
}) => {
  await open(page, "/instances/1");
  const meters = page.locator("[class*=meters] > *");
  await expect(meters.first()).toBeVisible();
  const w = await meters.evaluateAll((els) => els.map((e) => e.getBoundingClientRect().width));
  expect(w).toHaveLength(3);
  expect(w[2]!).toBeGreaterThan(w[0]! * 1.9);
  const link = page.getByRole("link", { name: /All activity/ });
  const gap = await link.evaluate(
    (a) => a.parentElement!.getBoundingClientRect().right - a.getBoundingClientRect().right,
  );
  expect(gap).toBeLessThanOrEqual(1);
});

test("stacked banners start their sentences at one edge, whatever their mark", async ({ page }) => {
  await open(page, "/instances/1");
  const bodies = page.locator("main [class*=alertBody]");
  await expect(bodies.first()).toBeVisible();
  // The banners of the first card that stacks them (Status).
  const m = await bodies.evaluateAll((els) =>
    els
      .filter((e) => e.parentElement!.parentElement === els[0]!.parentElement!.parentElement)
      .map((e) => ({
        left: e.getBoundingClientRect().left,
        mark: e.previousElementSibling?.querySelector("svg")?.getAttribute("class") ?? "",
      })),
  );
  expect(new Set(m.map((x) => x.mark)).size).toBeGreaterThan(1);
  expect(spread(m.map((x) => x.left))).toBeLessThanOrEqual(0.5);
});

test("connections: an address sits under its row's name, in a column wide enough for it", async ({
  page,
}) => {
  await open(page, "/settings/connections");
  for (const table of [
    "Usenet providers",
    "Proxies",
    "Download clients",
    "Notification channels",
  ]) {
    const t = page.getByRole("table", { name: table });
    await expect(t, table).toBeVisible();
    expect(await t.getByRole("columnheader", { name: /^(Address|Server)$/ }).count(), table).toBe(
      0,
    );
    const m = await t
      .locator("tbody tr")
      .first()
      .evaluate((row) => {
        const cell = row.cells[0]!;
        const address = cell.querySelector("code")!;
        return {
          width: cell.getBoundingClientRect().width,
          under: address.getBoundingClientRect().top - cell.getBoundingClientRect().top,
        };
      });
    expect(m.width, table).toBeGreaterThanOrEqual(158);
    expect(m.under, table).toBeGreaterThan(20);
  }
});

test("proxies: a failed test's chip is as wide as its words, and Usenet traffic stands apart", async ({
  page,
}) => {
  await open(page, "/settings/connections");
  const failed = page.getByRole("table", { name: "Proxies" }).getByText("Test failed");
  await expect(failed.first()).toBeVisible();
  const room = await failed.first().evaluate((chip) => {
    const words = document.createRange();
    words.selectNodeContents(chip);
    return chip.getBoundingClientRect().width - words.getBoundingClientRect().width;
  });
  expect(room).toBeLessThan(24);
  const gap = await page.getByText("Usenet traffic", { exact: true }).evaluate((legend) => {
    const table = legend.closest("section, article, div[class*=card]")!.querySelector("table")!;
    return legend.getBoundingClientRect().top - table.getBoundingClientRect().bottom;
  });
  expect(gap).toBeGreaterThanOrEqual(40);
});

test("sessions: this session's row carries no stand-in for a button", async ({ page }) => {
  await open(page, "/settings/account");
  await expect(page.getByText("This session").first()).toBeVisible();
  await expect(page.getByText("Sign out to end it")).toHaveCount(0);
});

test("snapshots: a row's buttons end at the table's edge", async ({ page }) => {
  // The snapshot list moved from the Data page to the Database page, under Scheduled snapshots.
  await open(page, "/settings/database");
  const del = page.getByRole("button", { name: /^Delete / }).first();
  await expect(del).toBeVisible();
  const gap = await del.evaluate(
    (b) => b.closest("td")!.getBoundingClientRect().right - b.getBoundingClientRect().right,
  );
  expect(gap).toBeLessThan(20);
});

test("findings on a phone: a view's focus ring is drawn inside the strip that scrolls", async ({
  page,
}) => {
  await open(page, "/findings", phone);
  const view = page.getByRole("button", { name: /^Can't tell/ });
  await expect(view).toBeVisible();
  await page.getByRole("button", { name: /^Needs fixing/ }).focus();
  await page.keyboard.press("Tab");
  await expect(view).toBeFocused();
  const ring = await view.evaluate((b) => {
    const st = getComputedStyle(b);
    return { width: parseFloat(st.outlineWidth), offset: parseFloat(st.outlineOffset) };
  });
  expect(ring.width).toBeGreaterThan(0);
  expect(ring.offset).toBeLessThan(0);
});

test("findings drawer: an episode's Ignore series stands in the row of its other buttons", async ({
  page,
}) => {
  await page.setViewportSize(desktop);
  const base = fake("GET", "/items/1") as { item: object };
  await mount(page, {
    "GET /items/{id}": {
      ...base,
      item: { ...base.item, media: "episode", series_arr_id: 7, season: 1, episode: 2 },
      series_ignore: null,
    },
  });
  await page.goto("/findings?item=1");
  const series = page.getByRole("button", { name: /^Ignore (series|movie)…$/ });
  await expect(series).toBeVisible();
  const tops = await Promise.all(
    [series, page.getByRole("dialog").getByRole("button", { name: "Rescan" })].map(
      async (b) => (await b.boundingBox())!.y,
    ),
  );
  expect(spread(tops)).toBeLessThanOrEqual(1);
});

test("quality claims: a quality's name stays on one line", async ({ page }) => {
  await open(page, "/downloads/claims");
  const cell = page.getByRole("cell", { name: "Bluray-1080p" }).first();
  await expect(cell).toBeVisible();
  const lines = await cell.evaluate((td) => {
    const words = document.createRange();
    words.selectNodeContents(td);
    return words.getClientRects().length;
  });
  expect(lines).toBe(1);
});

test("history: the forecast's days stand apart from the limit named after them", async ({
  page,
}) => {
  await open(page, "/history");
  const table = page.getByRole("table").filter({ hasText: "Then held by" }).first();
  await expect(table).toBeVisible();
  const gap = await table.evaluate((t) => {
    const cells = t.querySelector("tbody tr")!.querySelectorAll("td");
    const words = (c: Element) => {
      const r = document.createRange();
      r.selectNodeContents(c);
      return r.getBoundingClientRect();
    };
    return words(cells[cells.length - 1]!).left - words(cells[cells.length - 2]!).right;
  });
  expect(gap).toBeGreaterThanOrEqual(36);
});

test("downloads: the quick picks under To review are drawn as buttons", async ({ page }) => {
  await open(page, "/downloads", phone);
  const picks = page.getByRole("group", { name: "Select by kind" }).getByRole("button");
  await expect(picks.first()).toBeVisible();
  const borders = await picks.evaluateAll((bs) =>
    bs.map((b) => getComputedStyle(b).borderTopColor !== "rgba(0, 0, 0, 0)"),
  );
  expect(borders.every(Boolean)).toBe(true);
});

test("upcoming on a phone: the kind is a filter beside the others, each at its words' width", async ({
  page,
}) => {
  await open(page, "/upcoming", phone);
  // The three filters fold behind one button on a phone.
  await page.getByRole("button", { name: "Filters" }).click();
  const kind = page.getByRole("combobox", { name: "Catalog" });
  await expect(kind).toBeVisible();
  await expect(page.getByRole("group", { name: "Catalog" })).toHaveCount(0);
  for (const name of ["Catalog", "Season", "Format"]) {
    const room = await page.getByRole("combobox", { name }).evaluate((sel) => {
      const probe = document.createElement("span");
      probe.style.cssText = `position:absolute;visibility:hidden;white-space:nowrap;font:${getComputedStyle(sel).font}`;
      probe.textContent = (sel as HTMLSelectElement).selectedOptions[0]?.textContent ?? "";
      document.body.append(probe);
      const st = getComputedStyle(sel);
      const inner = sel.clientWidth - parseFloat(st.paddingLeft) - parseFloat(st.paddingRight);
      const need = probe.getBoundingClientRect().width;
      probe.remove();
      return inner - need;
    });
    expect(room, name).toBeGreaterThanOrEqual(0);
  }
});

for (const [name, size] of [
  ["desktop", desktop],
  ["phone", phone],
] as const)
  test(`discovery ${name}: a rule's buttons stand on its name's line`, async ({ page }) => {
    await open(page, "/discovery", size);
    const edits = page.getByRole("button", { name: /^Edit / });
    await expect(edits.first()).toBeVisible();
    const off = await edits.evaluateAll((bs) =>
      bs.map((b) => {
        const mid = (e: Element) => {
          const r = e.getBoundingClientRect();
          return r.top + r.height / 2;
        };
        return Math.abs(mid(b) - mid(b.closest("section")!.querySelector("h2")!));
      }),
    );
    expect(off.length).toBeGreaterThan(1);
    expect(Math.max(...off)).toBeLessThan(8);
    if (name === "desktop") {
      const head = page.getByRole("columnheader", { name: "Last success" });
      expect((await head.boundingBox())!.height).toBeLessThan(40);
    }
  });

test("nzb library: the list is a card, names get the room, a plain menu has no empty gutter", async ({
  page,
}) => {
  await open(page, "/nzb-library");
  const table = page.getByRole("table", { name: "Saved NZB files" });
  await expect(table).toBeVisible();
  const m = await table.evaluate((t) => ({
    radius: parseFloat(getComputedStyle(t.parentElement!).borderTopLeftRadius),
    name: t.querySelector("tbody th")!.getBoundingClientRect().width,
  }));
  expect(m.radius).toBeGreaterThan(4);
  expect(m.name).toBeGreaterThan(200);
  await page
    .getByRole("button", { name: /^More actions for/ })
    .first()
    .click();
  const item = page.getByRole("menuitem", { name: "Move…" });
  await expect(item).toBeVisible();
  expect(await item.evaluate((i) => parseFloat(getComputedStyle(i).paddingLeft))).toBeLessThan(16);
});

test("add your own NZB: the fields are as wide as the dialog's row of buttons", async ({
  page,
}) => {
  await open(page, "/nzb-library");
  await page.getByRole("button", { name: "Add your own NZB" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toBeVisible();
  const rights = await Promise.all(
    [dialog.getByLabel("Name"), dialog.getByRole("button", { name: "Add" })].map(async (l) => {
      const b = (await l.boundingBox())!;
      return b.x + b.width;
    }),
  );
  expect(spread(rights)).toBeLessThanOrEqual(2);
});

test("target: the hunting card's sentence heads its fields across the card", async ({ page }) => {
  await open(page, "/targets/1");
  const intro = page.getByText(/^Each choice replaces the instance/);
  await expect(intro).toBeVisible();
  const share = await intro.evaluate(
    (p) => p.getBoundingClientRect().width / p.parentElement!.getBoundingClientRect().width,
  );
  expect(share).toBeGreaterThan(0.8);
});

test("request log: the search spans the row over its filters", async ({ page }) => {
  await open(page, "/indexers/requests");
  const box = page.getByRole("searchbox");
  await expect(box).toBeVisible();
  const share = await box.evaluate(
    (i) =>
      i.getBoundingClientRect().width / i.closest("[role=toolbar]")!.getBoundingClientRect().width,
  );
  expect(share).toBeGreaterThan(0.9);
});

test("language titles: the switches stand apart from the table over them", async ({ page }) => {
  await open(page, "/titles");
  const heading = page.getByRole("heading", { name: "Switches" });
  await expect(heading).toBeVisible();
  const gap = await heading.evaluate((h) => {
    const table = h.closest("section")!.querySelector("table")!;
    return h.getBoundingClientRect().top - table.getBoundingClientRect().bottom;
  });
  expect(gap).toBeGreaterThanOrEqual(28);
});

test("library on a phone: the filters fold behind a button, the order ends at the list's edge", async ({
  page,
}) => {
  await open(page, "/library", phone);
  const sort = page.getByRole("combobox", { name: "Sort" });
  const fold = page.getByRole("button", { name: "Filters" });
  await expect(sort).toBeVisible();
  // Folded, the six selects do not push the titles down the screen.
  await expect(page.getByRole("combobox", { name: "Monitored" })).toHaveCount(0);
  const [s, b] = [(await sort.boundingBox())!, (await fold.boundingBox())!];
  expect(Math.abs(s.x + s.width - (b.x + b.width))).toBeLessThanOrEqual(2);
  await fold.click();
  await expect(page.getByRole("combobox", { name: "Monitored" })).toBeVisible();
});

test("sidebar: the page list shades the edge it scrolls under", async ({ page }) => {
  await open(page, "/smart-indexing");
  const list = page.getByRole("navigation", { name: "Main" });
  await expect(list).toBeVisible();
  // Every task open: the list is longer than the screen.
  const folded = list.locator('button[aria-expanded="false"]');
  while (await folded.count()) await folded.first().click();
  const m = await list.evaluate((el) => ({
    more: el.scrollHeight - el.clientHeight,
    shades: getComputedStyle(el).backgroundImage.split("linear-gradient").length - 1,
  }));
  expect(m.more).toBeGreaterThan(0);
  expect(m.shades).toBe(4);
});

test("edit an instance on a phone: the dialog's buttons fill their rows", async ({ page }) => {
  await open(page, "/instances/1?edit=1", phone);
  const dialog = page.getByRole("dialog");
  const save = dialog.getByRole("button", { name: "Save instance" });
  await expect(save).toBeVisible();
  // The row's own width is what its padding leaves: on a phone the footer is padded like the
  // dialog, whose lower edge it covers.
  const [b, row] = await save.evaluate((el) => {
    const cs = getComputedStyle(el.parentElement!);
    return [
      el.getBoundingClientRect().width,
      el.parentElement!.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight),
    ];
  });
  // Alone on its row it spans it; sharing a row it takes its share. Never a stub at one end.
  const tops = await dialog
    .locator("[class*=dialogFooter] > *")
    .evaluateAll((els) => els.map((e) => Math.round(e.getBoundingClientRect().top)));
  const alone = tops.filter((t) => t === tops[tops.length - 1]).length === 1;
  if (alone) expect(b!).toBeGreaterThan(row! - 2);
});

test("preflight: an assignment the delay does not cover is marked, not only worded", async ({
  page,
}) => {
  await open(page, "/instances/1?tab=preflight");
  const panel = page.getByRole("region", { name: "Delay for the wanted language" });
  await expect(panel).toBeVisible();
  await expect(panel.getByText("Not covered", { exact: true }).first()).toBeVisible();
});

test("streams: the providers' headings are short in the table and whole in a phone's card", async ({
  page,
}) => {
  await open(page, "/streams");
  const table = page.getByRole("table", { name: "Provider connections" });
  await expect(table).toBeVisible();
  const head = await table.evaluate((t) => t.tHead!.getBoundingClientRect().height);
  expect(head).toBeLessThan(60);
  await expect(table.getByRole("columnheader", { name: "Connections opened" })).toHaveText(
    "Opened",
  );
  expect(
    await table.evaluate((t) => t.tBodies[0]!.rows[0]!.cells[5]!.getAttribute("data-label")),
  ).toBe("Connections opened");
});
