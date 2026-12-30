import { expect } from "@playwright/test";
import { instance, item } from "../src/test/fixtures";
import { fake } from "./synth";
import { audit } from "./scene";

// Findings: group rows, bulk release checks, unclear-subtitle notice and chip, the item drawer.
const ep = (id: number, series: number, season: number) =>
  item(id, {
    media: "episode",
    title: `Show ${series} With A Rather Long Name To Wrap`,
    series_arr_id: series,
    season,
    episode: id,
    release_check: {
      verdict: ["fixable", "rejected", "nothing_better", "no_releases", "unverifiable"][id % 5],
      checked_at: 1_800_000_000 - 100,
      current: true,
    },
  } as never);
const items = [ep(1, 1, 1), ep(2, 1, 1), ep(3, 1, 2), ep(4, 2, 1), ep(5, 2, 1), ep(6, 2, 1)];
const facets = {
  total: 6,
  status: { violation: 6 },
  kind: { audio: 6 },
  instance: { "1": 6 },
  blocked: 0,
  subs_unclear: 2,
};

function overrides() {
  const base = fake("GET", "/items/1");
  const detail = (id: number) => ({
    ...base,
    item: items[id - 1],
    // Item 2 has nothing set, so the drawer offers "Correct it" and no series ignore.
    original_override: id === 2 ? null : "de",
    original_language: { code: "en", name: "English", raw: "English" },
    series_ignore: id === 2 ? null : base.series_ignore,
    waiver:
      id === 2
        ? null
        : {
            accepted_file: true,
            file_kinds: ["audio"],
            file_source: "bazarr",
            kinds: ["audio"],
            note: null,
            updated_at: 1_800_000_000 - 50,
          },
  });
  return {
    "GET /items/{id}": ({ url }: { url: URL }) => detail(Number(url.pathname.split("/").pop())),
    "GET /items": { items, next_cursor: null },
    "GET /items/facets": facets,
    "GET /instances": [instance()],
    "GET /languages": [
      { code: "de", name: "German" },
      { code: "en", name: "English" },
    ],
    "POST /items/group-hunt": ({ body }: { body: { dry_run: boolean } }) =>
      body.dry_run ? { items: 12, searches: 1, queued: 0 } : { items: 12, searches: 1, queued: 12 },
    "POST /items/release-checks": { started: 2, fresh: 1, ineligible: 1, refused: 1 },
  };
}

audit("findings", overrides, [
  {
    name: "list",
    route: "/findings",
    expect: (p) => expect(p.getByRole("grid", { name: "Findings" })).toBeVisible(),
  },
  {
    name: "group hunt dialog",
    route: "/findings?group=series",
    expect: (p) => expect(p.getByRole("treegrid", { name: "Findings" })).toBeVisible(),
    dialog: {
      open: (p) =>
        p
          .getByRole("button", { name: /^Hunt season/ })
          .first()
          .click(),
    },
  },
  {
    name: "unclear subtitles chip",
    route: "/findings?subs_unclear=1",
    expect: (p) => expect(p.getByRole("grid", { name: "Findings" })).toBeVisible(),
  },
  {
    name: "bulk bar",
    route: "/findings",
    act: async (p) => {
      await p.getByRole("checkbox").nth(1).check();
      await p.getByRole("checkbox").nth(2).check();
      await expect(p.getByRole("button", { name: "Check releases" })).toBeVisible();
    },
  },
  {
    name: "bulk check result",
    route: "/findings",
    act: async (p) => {
      await p.getByRole("checkbox").nth(1).check();
      await p.getByRole("checkbox").nth(2).check();
      await p.getByRole("button", { name: "Check releases" }).click();
      await expect(p.getByText(/Checking 2 items/).first()).toBeVisible();
    },
  },
  {
    name: "drawer correct it",
    route: "/findings?item=2",
    expect: (p) => expect(p.getByRole("button", { name: "Correct it" })).toBeVisible(),
    act: async (p) => {
      await p.getByRole("button", { name: "Correct it" }).click();
      await expect(p.getByLabel(/Original language for/)).toBeVisible();
    },
    within: "dialog",
  },
  {
    name: "drawer ignore dialog",
    route: "/findings?item=2",
    expect: (p) => expect(p.getByRole("button", { name: "Ignore…" })).toBeVisible(),
    dialog: { open: (p) => p.getByRole("button", { name: "Ignore…" }).first().click() },
  },
  {
    name: "drawer series ignore",
    route: "/findings?item=1",
    // The made-up instance is a Radarr, whose word for a title it takes.
    expect: (p) =>
      expect(p.getByRole("button", { name: /(Unignore|Ignore) (series|movie)/ })).toBeVisible(),
    within: "dialog",
  },
  {
    name: "item drawer",
    route: "/findings?item=1",
    expect: (p) => expect(p.getByRole("dialog")).toBeVisible(),
    within: "[role=dialog]",
  },
  {
    name: "drawer closes with Escape",
    route: "/findings?item=1",
    expect: (p) => expect(p.getByRole("dialog")).toBeVisible(),
    act: async (p) => {
      await p.keyboard.press("Escape");
      await expect(p.getByRole("dialog")).toHaveCount(0);
    },
  },
]);
