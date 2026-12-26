import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { Schemas } from "../../api/client";
import { instance, SETTINGS } from "../../test/fixtures";
import { apiError, mockApi, type Reply } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { fillDays, ReleaseFilterPage } from "./ReleaseFilterPage";

type Report = Schemas["FilterReport"];

const today = Math.floor(Date.now() / 86_400_000);

const DAY: Schemas["FilterDay"] = {
  day: today,
  judged: 200,
  removed: 50,
  kept_unknown: 30,
  kept_guard: 1,
  quality_not_allowed: 20,
  below_min_format_score: 10,
  not_an_upgrade: 14,
  size_limit: 4,
  release_profile: 2,
};

function report(over: Partial<Report> = {}): Report {
  return {
    instance_id: 1,
    mode: "log",
    upgrades: true,
    today,
    days: [DAY],
    recent: [
      {
        at: Math.floor(Date.now() / 1000) - 60,
        indexer_id: 3,
        title: "The.Godfather.1972.720p.BluRay.x264-GRP",
        rule: "quality_not_allowed",
        profile_id: 1,
        would: true,
      },
    ],
    engine: {
      profiles: 3,
      profiles_in_use: 2,
      formats: 12,
      unsupported: [{ implementation: "LanguageSpecification", count: 4 }],
      broken: ["Odd format"],
      runaway_patterns: 0,
    },
    ...over,
  };
}

const RECORDING = instance({
  id: 1,
  name: "Radarr",
  settings: { ...SETTINGS, filter_mode: "log" },
});

const EXPLAINED = {
  instance_id: 1,
  verdict: "remove",
  recorded: false,
  rule: "below_min_format_score",
  profile_id: 4,
  quality: "WEBDL-1080p",
  group: "GRP",
  languages: ["German"],
  item: "The Matrix",
  revised: false,
  file: { quality: "HDTV-720p", cf_score: 10, cutoff_not_met: true },
  release_profiles: [],
  profiles: [
    {
      id: 4,
      name: "HD",
      quality: "allowed",
      upgrade_allowed: true,
      min_format_score: 100,
      cutoff_format_score: 200,
      min_upgrade_format_score: 1,
      score_low: 50,
      score_high: 50,
      formats: [
        { id: 1, name: "German", score: 50, matched: "pass", unknown: [] },
        { id: 2, name: "Bad group", score: -10, matched: "fail", unknown: [] },
      ],
      rule: "below_min_format_score",
      unsure: false,
      doubts: [],
    },
    {
      id: 5,
      name: "Any",
      quality: "unknown",
      upgrade_allowed: false,
      min_format_score: 0,
      cutoff_format_score: 0,
      min_upgrade_format_score: 1,
      score_low: 0,
      score_high: 80,
      formats: [{ id: 3, name: "x265", score: 80, matched: "unknown", unknown: ["no_group"] }],
      rule: null,
      unsure: true,
      doubts: ["score"],
    },
  ],
};

describe("Release filter tester and rules", () => {
  const server = (extra = {}) =>
    mockApi({
      "GET /instances": { status: 200, body: [RECORDING] },
      "GET /indexers": { status: 200, body: [{ id: 3, name: "Usenet one" }] },
      "GET /instances/{id}/release-filter": { status: 200, body: report() },
      ...extra,
    });

  it("says when the item's judgement of an RSS release is only recorded", async () => {
    server({
      "GET /instances": {
        status: 200,
        body: [{ ...RECORDING, settings: { ...SETTINGS, filter_mode: "on" } }],
      },
      "GET /instances/{id}/release-filter": {
        status: 200,
        body: {
          ...report(),
          mode: "on",
          recent: [
            {
              at: 1_760_000_000,
              indexer_id: 3,
              title: "The.Matrix.1999.720p.BluRay.x264-GRP",
              rule: "quality_not_allowed",
              profile_id: 4,
              would: true,
            },
          ],
        },
      },
      "GET /instances/{id}/release-filter/explain": {
        status: 200,
        body: { ...EXPLAINED, recorded: true },
      },
    });
    renderPage(<ReleaseFilterPage />, { path: "/indexers/filter" });
    const box = await screen.findByRole("region", { name: "Try a release" });
    expect(screen.getByText(/Only recorded: judged by the item it names/)).toBeTruthy();
    fireEvent.change(within(box).getByLabelText("Release name"), {
      target: { value: "The.Matrix" },
    });
    fireEvent.click(within(box).getByRole("button", { name: "Judge it" }));
    expect(await within(box).findByText("Would be removed")).toBeTruthy();
    expect(within(box).getByText(/only records that for RSS/)).toBeTruthy();
  });

  it("judges a name and says what each profile answered", async () => {
    const api = server({
      "GET /instances/{id}/release-filter/explain": { status: 200, body: EXPLAINED },
    });
    renderPage(<ReleaseFilterPage />, { path: "/indexers/filter" });
    const box = await screen.findByRole("region", { name: "Try a release" });
    const judge = within(box).getByRole<HTMLButtonElement>("button", { name: "Judge it" });
    expect(judge.disabled).toBe(true);
    fireEvent.change(within(box).getByLabelText("Release name"), {
      target: { value: " The.Matrix.1999.German.1080p.WEB-DL-GRP " },
    });
    fireEvent.change(within(box).getByLabelText(/^Size in GiB/), { target: { value: "1.5" } });
    fireEvent.change(within(box).getByLabelText(/^Indexer/), { target: { value: "3" } });
    fireEvent.click(judge);
    // The instance only records, so nothing is really removed.
    expect(await within(box).findByText("Would be removed")).toBeTruthy();
    const q = api.find("GET", "/instances/1/release-filter/explain")[0]?.url.searchParams;
    expect(q?.get("title")).toBe("The.Matrix.1999.German.1080p.WEB-DL-GRP");
    expect(q?.get("size")).toBe(String(1.5 * 1024 ** 3));
    expect(q?.get("indexer")).toBe("3");
    expect(q?.has("query")).toBe(false);

    const rows = within(box).getAllByRole("row");
    expect(within(rows[1] as HTMLElement).getByText("Allowed")).toBeTruthy();
    expect(within(rows[1] as HTMLElement).getByText(/German \(\+50\)/)).toBeTruthy();
    // What did not match is not worth a line.
    expect(within(rows[1] as HTMLElement).queryByText(/Bad group/)).toBeNull();
    expect(within(rows[2] as HTMLElement).getByText("0 to 80")).toBeTruthy();
    expect(within(rows[2] as HTMLElement).getByText(/Not sure: the score depends/)).toBeTruthy();
    expect(within(rows[2] as HTMLElement).getByText(/x265 \(\+80\), could not tell/)).toBeTruthy();
  });

  it("shows the sizes taken and what each release profile says", async () => {
    const words = { id: 1, name: "German", required: ["german"], ignored: [], refuses: "fail" };
    const body = {
      ...EXPLAINED,
      rule: "size_limit",
      size_limit: { minutes_low: 40, minutes_high: 60, min: 1024 ** 3, max: 5 * 1024 ** 3 },
      size_maximum: 9 * 1024 ** 3,
      release_profiles: [
        { ...words, has_required: "pass" },
        { ...words, id: 2, name: "", has_required: "fail", refuses: "pass" },
        { ...words, id: 3, name: "No cam", required: [], ignored: ["cam"], refuses: "pass" },
        { ...words, id: 4, name: "Odd", has_required: "unknown", refuses: "unknown" },
      ],
      profiles: [{ ...EXPLAINED.profiles[1], doubts: ["size_runtime"] }],
    };
    server({ "GET /instances/{id}/release-filter/explain": { status: 200, body } });
    renderPage(<ReleaseFilterPage />, { path: "/indexers/filter" });
    const box = await screen.findByRole("region", { name: "Try a release" });
    fireEvent.change(within(box).getByLabelText("Release name"), { target: { value: "A" } });
    fireEvent.click(within(box).getByRole("button", { name: "Judge it" }));
    expect(await within(box).findByText("Size outside the limits")).toBeTruthy();
    expect(within(box).getByText("1.0 GB to 5.0 GB for 40 to 60 minutes")).toBeTruthy();
    expect(within(box).getByText("9.0 GB")).toBeTruthy();
    expect(within(box).getByText(/^Not sure: the size, as the length/)).toBeTruthy();
    const list = within(box).getByRole("list", { name: "Answer of each release profile" });
    expect(
      within(list)
        .getAllByRole("listitem")
        .map((li) => li.textContent),
    ).toEqual([
      "German: takes it",
      "#2: holds none of german",
      "No cam: holds cam",
      "Odd: could not tell",
    ]);
  });

  it("says in words why it is not sure of a quality or the languages", async () => {
    const unsure = {
      ...EXPLAINED,
      verdict: "keep_unsure",
      rule: null,
      quality: null,
      languages: null,
    };
    let body = { ...unsure, quality_unparsed: "versions_differ", languages_unknown: "no_item" };
    server({ "GET /instances/{id}/release-filter/explain": () => ({ status: 200, body }) });
    renderPage(<ReleaseFilterPage />, { path: "/indexers/filter" });
    const box = await screen.findByRole("region", { name: "Try a release" });
    fireEvent.change(within(box).getByLabelText("Release name"), { target: { value: "A" } });
    fireEvent.click(within(box).getByRole("button", { name: "Judge it" }));
    expect(
      await within(box).findByText(
        "Not sure. Versions of Radarr and Sonarr read the name differently.",
      ),
    ).toBeTruthy();
    expect(within(box).getByText("Not sure. No library item to compare with.")).toBeTruthy();

    // A reason this page does not know yet, and an instance whose formats ask for no language.
    body = { ...unsure, quality_unparsed: "something_new", languages_unknown: null as never };
    fireEvent.click(within(box).getByRole("button", { name: "Judge it" }));
    expect(await within(box).findByText("Not sure. something_new.")).toBeTruthy();
    expect(within(box).getByText(/no custom format needs them/)).toBeTruthy();
  });

  it("refuses a size that is not one and shows a failed judgement", async () => {
    const api = server({
      "GET /instances/{id}/release-filter/explain": {
        status: 404,
        body: apiError("not_found", "Not here."),
      },
    });
    renderPage(<ReleaseFilterPage />, { path: "/indexers/filter" });
    const box = await screen.findByRole("region", { name: "Try a release" });
    fireEvent.change(within(box).getByLabelText("Release name"), { target: { value: "A" } });
    fireEvent.change(within(box).getByLabelText(/^Size in GiB/), { target: { value: "big" } });
    fireEvent.submit(within(box).getByRole("button", { name: "Judge it" }));
    expect(api.find("GET", "/instances/1/release-filter/explain")).toHaveLength(0);
    fireEvent.change(within(box).getByLabelText(/^Size in GiB/), { target: { value: "" } });
    fireEvent.click(within(box).getByRole("button", { name: "Judge it" }));
    expect(await within(box).findByText(/Not here\./)).toBeTruthy();
  });

  it("counts the name and the search in bytes and refuses a size past what the server reads", async () => {
    const api = server({});
    renderPage(<ReleaseFilterPage />, { path: "/indexers/filter" });
    const box = await screen.findByRole("region", { name: "Try a release" });
    const judge = within(box).getByRole("button", { name: "Judge it" });
    // 300 characters, 600 bytes: the server's limit is 512 bytes.
    fireEvent.change(within(box).getByLabelText("Release name"), {
      target: { value: "ä".repeat(300) },
    });
    expect(within(box).getByText(/At most 512 bytes/)).toBeTruthy();
    fireEvent.submit(judge);
    fireEvent.change(within(box).getByLabelText("Release name"), { target: { value: "A" } });
    fireEvent.change(within(box).getByLabelText(/^Search/), {
      target: { value: `q=${"ü".repeat(1500)}` },
    });
    expect(within(box).getByText(/At most 2,048 bytes/)).toBeTruthy();
    fireEvent.submit(judge);
    fireEvent.change(within(box).getByLabelText(/^Search/), { target: { value: "" } });
    fireEvent.change(within(box).getByLabelText(/^Size in GiB/), { target: { value: "1e30" } });
    fireEvent.submit(judge);
    expect(api.find("GET", "/instances/1/release-filter/explain")).toHaveLength(0);
  });

  it("loads the rules only when they are opened", async () => {
    const api = server({
      "GET /instances/{id}/release-filter/rules": {
        status: 200,
        body: {
          instance_id: 1,
          in_use: [4],
          profiles: [
            {
              id: 4,
              name: "HD",
              upgradeAllowed: true,
              minFormatScore: 100,
              cutoffFormatScore: 200,
              formatItems: [
                { format: 1, score: 50 },
                { format: 2, score: 0 },
              ],
            },
          ],
          formats: [{ id: 1, name: "German", specifications: [{}, {}] }],
          limits: {
            sizes: [
              { quality: "WEBDL-1080p", min: 10, max: null },
              { quality: "SDTV", min: 0, max: null },
            ],
            maximum_size: 2048,
            release_profiles: [{ id: 1, name: "German" }],
          },
        },
      },
    });
    renderPage(<ReleaseFilterPage />, { path: "/indexers/filter" });
    const card = await screen.findByRole("region", { name: "Release filter of Radarr" });
    const summary = await within(card).findByText("What it judges with");
    expect(api.find("GET", "/instances/1/release-filter/rules")).toHaveLength(0);
    const details = summary.closest("details") as HTMLDetailsElement;
    details.open = true;
    fireEvent(details, new Event("toggle"));
    const table = await within(card).findByRole("table", {
      name: "Quality profiles the filter judges with",
    });
    const cells = within(table)
      .getAllByRole("cell")
      .map((c) => c.textContent);
    expect(cells).toEqual(["HD", "Yes", "Allowed", "100", "200", "1"]);
    expect(within(card).getByText(/German \(2 conditions\)/)).toBeTruthy();
    expect(
      within(card).getByText(
        "Size limits for 1 quality. No release over 2.0 GB. 1 release profile: German.",
      ),
    ).toBeTruthy();
  });
});

const tally = (judged: number, removed: number, unsure: number) => ({
  judged,
  removed,
  kept_sure: judged - removed - unsure,
  kept_unsure: unsure,
  kept_guard: 0,
  quality_not_allowed: removed,
  below_min_format_score: 0,
  not_an_upgrade: 0,
});

const SAMPLE = {
  at: 1_700_000_000,
  indexer_id: 3,
  scope: "text_search",
  title: "The.Godfather.1972.UHDBDRip.x265",
  size: 0,
  item: null,
  file: null,
  quality: null,
  quality_unparsed: "versions_differ",
  group: null,
  languages: null,
  languages_unknown: null,
  routes: ["quality_unparsed", "score"],
  profiles: [
    {
      id: 1,
      name: "HD-1080p",
      score_low: -10,
      score_high: 0,
      min_format_score: 0,
      rule: null,
      doubts: ["quality_unparsed", "score"],
      formats: [
        { id: 1, name: "LQ", score: -10, unknown: ["ReleaseGroupSpecification '': no_group"] },
      ],
    },
  ],
};

const DIAG = {
  since: 1_700_000_000,
  scopes: { item_with_file: tally(5, 3, 1), text_search: tally(1, 0, 1) },
  unsure: 2,
  routes: [
    { key: "quality_unparsed", count: 1 },
    { key: "score", count: 1 },
  ],
  only: [{ key: "score", count: 1 }],
  quality_unparsed: [{ key: "versions_differ", count: 1 }],
  quality_not_listed: [{ key: "HDTV-1080p", count: 1 }],
  languages_unknown: [{ key: "no_item", count: 1 }],
  upgrade: [],
  formats: [
    {
      id: 1,
      name: "LQ",
      unknown: 1,
      only: 0,
      conditions: [{ key: "ReleaseGroupSpecification '': no_group", count: 1 }],
    },
  ],
  profiles: [{ id: 1, name: "HD-1080p", unsure: 2 }],
  sample_keys: [
    { key: "format:1", count: 1 },
    { key: "route:score", count: 1 },
  ],
  samples: {},
  recent: [SAMPLE],
};

describe("why releases stay unsure", () => {
  const open = async () => {
    const card = await screen.findByRole("region", { name: "Release filter of Radarr" });
    const summary = await within(card).findByText("Why releases stay unsure");
    const details = summary.closest("details") as HTMLDetailsElement;
    details.open = true;
    fireEvent(details, new Event("toggle"));
    return card;
  };

  it("loads only when opened and puts the counts into words", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [RECORDING] },
      "GET /instances/{id}/release-filter": { status: 200, body: report() },
      "GET /instances/{id}/release-filter/diagnostics": (c) => ({
        status: 200,
        body: c.url.searchParams.get("samples")
          ? { ...DIAG, samples: { "format:1": [SAMPLE] } }
          : DIAG,
      }),
    });
    renderPage(<ReleaseFilterPage />, { path: "/indexers/filter" });
    await screen.findByRole("region", { name: "Release filter of Radarr" });
    expect(api.find("GET", "/instances/1/release-filter/diagnostics")).toHaveLength(0);
    const card = await open();
    const scopes = await within(card).findByRole("table", { name: "Releases by kind of search" });
    expect(within(scopes).getByText("Items with a file")).toBeTruthy();
    expect(within(scopes).getByText("Text searches")).toBeTruthy();
    const routes = within(card).getByRole("table", { name: "What could not be decided" });
    expect(
      within(routes).getByText(
        "The score depends on a format that could not be decided (the only doubt for 1)",
      ),
    ).toBeTruthy();
    const unread = within(card).getByRole("table", { name: "Why the quality could not be read" });
    expect(
      within(unread).getByText("Versions of Radarr and Sonarr read the name differently"),
    ).toBeTruthy();
    expect(within(card).getByText("No library item to compare with")).toBeTruthy();
    const formats = within(card).getByRole("table", { name: "Custom formats left undecided" });
    expect(within(formats).getByText("ReleaseGroupSpecification '': no_group ×1")).toBeTruthy();
    const recent = within(card).getByRole("list", { name: "The last releases kept unsure" });
    expect(within(recent).getByText("The.Godfather.1972.UHDBDRip.x265")).toBeTruthy();
    expect(within(recent).getByText(/quality not read: Versions of Radarr/)).toBeTruthy();
    expect(
      api.find("GET", "/instances/1/release-filter/diagnostics")[0]?.url.searchParams.get("recent"),
    ).toBe("10");

    // Examples of one reason at a time, asked for by key.
    fireEvent.change(within(card).getByLabelText("Examples of"), { target: { value: "format:1" } });
    const examples = await within(card).findByRole("list", { name: "Examples: Format LQ" });
    expect(within(examples).getByText(/LQ \(-10\): ReleaseGroupSpecification/)).toBeTruthy();
    expect(
      api
        .find("GET", "/instances/1/release-filter/diagnostics")
        .at(-1)
        ?.url.searchParams.get("samples"),
    ).toBe("format:1");
  });

  it("says so when nothing was judged since the start", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [RECORDING] },
      "GET /instances/{id}/release-filter": { status: 200, body: report() },
      "GET /instances/{id}/release-filter/diagnostics": {
        status: 404,
        body: apiError("not_found"),
      },
    });
    renderPage(<ReleaseFilterPage />, { path: "/indexers/filter" });
    const card = await open();
    expect(await within(card).findByText("Nothing judged since predatarr started")).toBeTruthy();
  });
});

describe("Release filter page", () => {
  it("shows what an instance's filter judged, would remove, and could not judge", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [RECORDING] },
      "GET /instances/{id}/release-filter": { status: 200, body: report() },
    });
    renderPage(<ReleaseFilterPage />, { path: "/indexers/filter" });
    const card = await screen.findByRole("region", { name: "Release filter of Radarr" });
    await within(card).findByText("Only recording");
    const tiles = within(card).getByRole("list", { name: "Releases judged for Radarr" });
    expect(within(tiles).getByText("Would be removed")).toBeTruthy();
    expect(within(tiles).getByText("200")).toBeTruthy();
    expect(within(tiles).getByText("50")).toBeTruthy();
    expect(within(card).getByRole("group", { name: /50 of 200 would be removed/ })).toBeTruthy();
    expect(within(card).getByText(/Language ×4/)).toBeTruthy();
    expect(within(card).getByText(/Odd format/)).toBeTruthy();
    fireEvent.click(within(card).getByText(/Would have removed lately/));
    const table = within(card).getByRole("table", { name: "Recently removed releases of Radarr" });
    expect(within(table).getByText("The.Godfather.1972.720p.BluRay.x264-GRP")).toBeTruthy();
    expect(within(table).getByText("Quality not allowed")).toBeTruthy();

    // The period is picked like the statistics' range.
    expect(screen.getByRole("button", { name: "30 days" }).getAttribute("aria-pressed")).toBe(
      "true",
    );
    fireEvent.click(screen.getByRole("button", { name: "7 days" }));
    await waitFor(() =>
      expect(
        api.find("GET", "/instances/1/release-filter").some((c) => c.url.search === "?days=7"),
      ).toBe(true),
    );
  });

  it("keeps the figures while another range loads, instead of a spinner", async () => {
    let answer: (r: Reply) => void = () => {};
    mockApi({
      "GET /instances": { status: 200, body: [RECORDING] },
      "GET /instances/{id}/release-filter": (c) =>
        c.url.searchParams.get("days") === "7"
          ? new Promise<Reply>((r) => (answer = r))
          : { status: 200, body: report() },
    });
    renderPage(<ReleaseFilterPage />, { path: "/indexers/filter" });
    const card = await screen.findByRole("region", { name: "Release filter of Radarr" });
    await within(card).findByRole("list", { name: "Releases judged for Radarr" });
    fireEvent.click(screen.getByRole("button", { name: "7 days" }));
    await waitFor(() => expect(card.getAttribute("aria-busy")).toBe("true"));
    expect(within(card).getByRole("list", { name: "Releases judged for Radarr" })).toBeTruthy();
    answer({ status: 200, body: report({ days: [{ ...DAY, judged: 7 }] }) });
    await waitFor(() => expect(card.getAttribute("aria-busy")).toBeNull());
  });

  it("explains an instance whose filter is off", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Sonarr" })] },
      "GET /instances/{id}/release-filter": {
        status: 200,
        body: report({ mode: "off", days: [], recent: [], engine: null }),
      },
    });
    renderPage(<ReleaseFilterPage />, { path: "/indexers/filter" });
    const card = await screen.findByRole("region", { name: "Release filter of Sonarr" });
    expect(await within(card).findByText(/every release reaches the instance/)).toBeTruthy();
    expect(within(card).queryByRole("list", { name: /Releases judged/ })).toBeNull();
  });

  it("fills the days nothing was judged on", () => {
    const filled = fillDays([{ ...DAY, day: 100 }], 3, 101);
    expect(filled.map((d) => [d.date, d.judged])).toEqual([
      ["1970-04-10", 0],
      ["1970-04-11", 200],
      ["1970-04-12", 0],
    ]);
  });
});

describe("the release filter page's help", () => {
  it("says there is no rule order and when a release is removed", async () => {
    mockApi({ "GET /instances": { status: 200, body: [] } });
    renderPage(<ReleaseFilterPage />, { path: "/indexers/filter" });
    const details = (await screen.findByText("How this page works")).closest(
      "details",
    ) as HTMLDetailsElement;
    details.open = true;
    fireEvent(details, new Event("toggle"));
    expect(screen.getByText("Nothing to order")).toBeTruthy();
    expect(screen.getByText(/only a definite no removes a release/)).toBeTruthy();
    expect(screen.getByText(/Log mode/)).toBeTruthy();
  });
});
