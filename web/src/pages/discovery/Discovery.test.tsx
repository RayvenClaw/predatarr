import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { instance } from "../../test/fixtures";
import { apiError, mockApi, type Call } from "../../test/mockApi";
import { renderApp } from "../../test/render";
import { formatPartialDate, planText, quarters, toDraft, type Candidate } from "./model";

const ME = { kind: "user", name: "admin" };
// The first render of a lazily loaded page waits for its chunk; give it time under load.
const LOAD = { timeout: 5_000 };
const SONARR = instance({ id: 2, kind: "sonarr", name: "Sonarr" });

function candidate(id: number, title: string, over: Partial<Candidate> = {}): Candidate {
  return {
    anilist_id: id,
    title,
    titles: { romaji: title, english: null, native: null },
    source: "anilist",
    format: "TV",
    status: "NOT_YET_RELEASED",
    start: { year: 2027, month: 1, day: null },
    episodes: 12,
    popularity: 50_000,
    country: "JP",
    origin: "MANGA",
    genres: ["Action"],
    tags: [],
    studios: ["Madhouse"],
    is_sequel: false,
    site_url: `https://anilist.co/anime/${id}`,
    mal_id: null,
    has_cover: false,
    mapping: { tvdb_id: 400000 + id, season: 1, via: "arm", confidence: "confirmed" },
    decision: {
      state: "proposed",
      reason: null,
      rule_id: 1,
      instance_id: 2,
      plan: { kind: "add_series", tvdb_id: 400000 + id },
      sonarr_series_id: null,
      warnings: [],
      updated_at: 1_700_000_000,
    },
    ...over,
  };
}

const STATUS = {
  enabled: true,
  running: false,
  next_run_at: 1_700_040_000,
  last_run: { started_at: 1_700_000_000, finished_at: 1_700_000_100, outcome: "ok", report: null },
  sources: {
    anilist: { last_ok_at: 1_700_000_000 },
    kitsu: {},
    jikan: {},
    arm: {},
    kometa: {},
    fribb: {},
  },
  lists: [],
  writes_last_24h: 3,
  max_adds_per_day: 25,
  counts: { proposed: 2 },
};

const SETTINGS = {
  discovery_enabled: false,
  fetch_interval: 43_200,
  seasons_ahead: 1,
  lookback_days: 14,
  max_pages: 20,
  anilist_rpm: 20,
  source_failover_after: 86_400,
  kitsu_fallback: true,
  jikan_fallback: false,
  mapping_list_refresh: 604_800,
  unmapped_give_up_days: 30,
  max_adds_per_run: 10,
  max_adds_per_day: 25,
};

function server(extra = {}) {
  return mockApi({
    "GET /auth/me": { status: 200, body: ME },
    "GET /instances": { status: 200, body: [instance(), SONARR] },
    "GET /discovery/status": { status: 200, body: STATUS },
    "GET /discovery/candidates": {
      status: 200,
      body: { items: [candidate(1, "Alpha Show"), candidate(2, "Beta Show")], next_cursor: null },
    },
    "POST /discovery/actions": (c) => ({
      status: 200,
      body: { affected: (c.body as { ids: number[] }).ids, skipped: [] },
    }),
    "GET /discovery/rules": { status: 200, body: [] },
    "GET /discovery/settings": { status: 200, body: SETTINGS },
    "GET /discovery/sonarr/{id}/options": {
      status: 200,
      body: {
        root_folders: ["/tv/anime", "/tv"],
        quality_profiles: [{ id: 4, name: "HD-1080p" }],
        tags: [],
      },
    },
    ...extra,
  });
}

describe("model", () => {
  it("formats partial dates, plans and broadcast quarters", () => {
    expect(formatPartialDate({ year: 2027, month: 1, day: null })).toBe("Jan 2027");
    expect(formatPartialDate({ year: 2027, month: null, day: null })).toBe("2027");
    expect(formatPartialDate({ year: null, month: null, day: null })).toBe("TBA");
    expect(formatPartialDate({ year: 2027, month: 3, day: 5 })).toBe("5 Mar 2027");
    expect(planText({ kind: "monitor_season", series_id: 7, tvdb_id: 1, season: 3 })).toBe(
      "Monitor season 3",
    );
    const q = quarters(new Date(2026, 11, 31), 2);
    expect(q.map((x) => [x.label, x.from, x.to])).toEqual([
      ["Fall 2026", 20261000, 20261299],
      ["Winter 2027", 20270100, 20270399],
    ]);
  });

  it("fills server defaults into stored rules", () => {
    const d = toDraft({
      name: "x",
      sonarr: { instance_id: 2, root_folder: "/tv", quality_profile_id: 4 },
    });
    expect(d.action).toBe("propose");
    expect(d.sonarr.tags).toEqual(["predatarr-discover"]);
    expect(d.match.sequels).toBe("library_only");
  });
});

describe("upcoming page", () => {
  it("lists proposals and approves the selected ones in one call", async () => {
    const api = server();
    renderApp("/upcoming");
    expect(await screen.findByRole("button", { name: "Alpha Show" }, LOAD)).toBeTruthy();
    expect(api.find("GET", "/discovery/candidates")[0]?.url.searchParams.get("state")).toBe(
      "proposed",
    );
    expect(screen.getAllByText("Will: Add series (TVDB 400001)")).toHaveLength(1);
    fireEvent.click(screen.getByLabelText("Select Alpha Show"));
    fireEvent.click(screen.getByLabelText("Select Beta Show"));
    const bar = screen.getByRole("region", { name: "Selection" });
    expect(within(bar).getByText("2 selected")).toBeTruthy();
    fireEvent.click(within(bar).getByRole("button", { name: "Add to Sonarr" }));
    await waitFor(() => expect(api.find("POST", "/discovery/actions")).toHaveLength(1));
    expect(api.find("POST", "/discovery/actions")[0]?.body).toEqual({
      action: "approve",
      ids: [1, 2],
    });
    await waitFor(() => expect(screen.queryByRole("region", { name: "Selection" })).toBeNull());
  });

  it("sends a selection larger than the server's 200-id limit in parts", async () => {
    const many = Array.from({ length: 250 }, (_, i) => candidate(i + 1, `Show ${i + 1}`));
    const api = server({
      "GET /discovery/candidates": { status: 200, body: { items: many, next_cursor: null } },
    });
    renderApp("/upcoming");
    expect(await screen.findByRole("button", { name: "Show 1" }, LOAD)).toBeTruthy();
    fireEvent.click(screen.getByLabelText(/Select all shown/));
    const bar = screen.getByRole("region", { name: "Selection" });
    expect(within(bar).getByText("250 selected")).toBeTruthy();
    fireEvent.click(within(bar).getByRole("button", { name: "Reject" }));
    await waitFor(() => expect(api.find("POST", "/discovery/actions")).toHaveLength(2));
    const sent = api
      .find("POST", "/discovery/actions")
      .map((c) => (c.body as { ids: number[] }).ids);
    expect(sent.map((ids) => ids.length)).toEqual([200, 50]);
    expect(new Set(sent.flat()).size).toBe(250);
    await waitFor(() => expect(screen.queryByRole("region", { name: "Selection" })).toBeNull());
  });

  it("switches views and filters through the URL", async () => {
    const api = server();
    renderApp("/upcoming");
    await screen.findByRole("button", { name: "Alpha Show" }, LOAD);
    fireEvent.click(screen.getByRole("tab", { name: "Added" }));
    await waitFor(() =>
      expect(api.find("GET", "/discovery/candidates").at(-1)?.url.searchParams.get("state")).toBe(
        "approved,adding,added,season_monitored",
      ),
    );
    fireEvent.change(screen.getByLabelText("Format"), { target: { value: "ONA" } });
    await waitFor(() =>
      expect(api.find("GET", "/discovery/candidates").at(-1)?.url.searchParams.get("format")).toBe(
        "ONA",
      ),
    );
  });

  it("maps a conflict by hand from a TVDB suggestion", async () => {
    const conflict = candidate(3, "Conflicted Show", {
      mapping: { tvdb_id: null, season: null, via: "conflict", confidence: "conflict" },
      decision: {
        state: "proposed",
        reason: "conflict",
        rule_id: 1,
        instance_id: 2,
        plan: null,
        sonarr_series_id: null,
        warnings: [],
        updated_at: 1,
      },
    });
    const api = server({
      "GET /discovery/candidates": { status: 200, body: { items: [conflict], next_cursor: null } },
      "GET /discovery/candidates/{id}": {
        status: 200,
        body: {
          ...conflict,
          synonyms: [],
          prequels: [],
          trace: [{ rule_id: 1, rule: "Seasonal", result: "match" }],
          evidence: { arm: { tvdb_id: 1, season: null }, kometa: { tvdb_id: 2, season: 1 } },
        },
      },
      "GET /discovery/candidates/{id}/tvdb-suggestions": {
        status: 200,
        body: [
          { tvdb_id: 430010, title: "Conflicted Show", year: 2027, in_library: false, seasons: 1 },
        ],
      },
    });
    renderApp("/upcoming");
    fireEvent.click(await screen.findByRole("button", { name: "Conflicted Show" }, LOAD));
    const sheet = await screen.findByRole("dialog");
    expect(await within(sheet).findByText(/Sources disagree/)).toBeTruthy();
    expect(within(sheet).queryByRole("button", { name: "Add to Sonarr" })).toBeNull();
    fireEvent.click(within(sheet).getByRole("button", { name: "Find on TVDB by title" }));
    fireEvent.click(await within(sheet).findByRole("button", { name: "Conflicted Show (2027)" }));
    expect(
      api
        .find("GET", "/discovery/candidates/3/tvdb-suggestions")[0]
        ?.url.searchParams.get("instance_id"),
    ).toBe("2");
    fireEvent.change(within(sheet).getByLabelText("Season"), { target: { value: "1" } });
    fireEvent.click(within(sheet).getByRole("button", { name: "Use this mapping" }));
    await waitFor(() => expect(api.find("POST", "/discovery/actions")).toHaveLength(1));
    expect(api.find("POST", "/discovery/actions")[0]?.body).toEqual({
      action: "map",
      ids: [3],
      tvdb_id: 430010,
      tvdb_season: 1,
    });
  });
});

describe("discovery page", () => {
  it("validates a new rule and creates it with the Sonarr defaults", async () => {
    const api = server({
      "POST /discovery/rules": (c: Call) => ({
        status: 201,
        body: {
          id: 1,
          position: 0,
          definition: (c.body as { definition: unknown }).definition,
          updated_at: 1,
        },
      }),
    });
    renderApp("/discovery");
    const newRule = await screen.findByRole("button", { name: "+ New rule" }, LOAD);
    // Enabled once a Sonarr instance is known.
    await waitFor(() => expect((newRule as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(newRule);
    const dialog = await screen.findByRole("dialog", { name: "New discovery rule" });
    await within(dialog).findByRole("option", { name: "/tv/anime" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create rule" }));
    expect(within(dialog).getByText("Use 1–64 characters.")).toBeTruthy();
    expect(api.find("POST", "/discovery/rules")).toHaveLength(0);

    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "Seasonal TV" } });
    fireEvent.click(within(dialog).getByLabelText(/Add it to Sonarr automatically/));
    fireEvent.click(within(dialog).getByRole("button", { name: "Create rule" }));
    await waitFor(() => expect(api.find("POST", "/discovery/rules")).toHaveLength(1));
    const body = api.find("POST", "/discovery/rules")[0]?.body as {
      position: number;
      definition: {
        name: string;
        action: string;
        sonarr: Record<string, unknown>;
        match: Record<string, unknown>;
      };
    };
    expect(body.position).toBe(0);
    expect(body.definition.name).toBe("Seasonal TV");
    expect(body.definition.action).toBe("add");
    expect(body.definition.sonarr).toMatchObject({
      instance_id: 2,
      root_folder: "/tv/anime",
      quality_profile_id: 4,
      tags: ["predatarr-discover"],
      monitor: "future",
    });
    expect(body.definition.match).toMatchObject({ countries: ["JP"], title_exclude: ["recap"] });
  });

  // The API's numbers are integers: a decimal would only get "The request is not valid." back.
  it("marks a decimal order or popularity instead of sending it", async () => {
    const api = server({
      "POST /discovery/rules": (c: Call) => ({
        status: 201,
        body: { id: 1, ...(c.body as object), updated_at: 1 },
      }),
      "POST /discovery/rules/preview": {
        status: 200,
        body: { candidates: 0, counts: [], samples: [], library_known: true },
      },
    });
    renderApp("/discovery");
    const newRule = await screen.findByRole("button", { name: "+ New rule" }, LOAD);
    await waitFor(() => expect((newRule as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(newRule);
    const dialog = await screen.findByRole("dialog", { name: "New discovery rule" });
    await within(dialog).findByRole("option", { name: "/tv/anime" });
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "Seasonal TV" } });
    fireEvent.change(within(dialog).getByLabelText("Order"), { target: { value: "1.5" } });
    fireEvent.change(within(dialog).getByLabelText("Minimum popularity"), {
      target: { value: "100.5" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Preview" }));
    expect(within(dialog).getByText("A whole number from 0 to 10000000.")).toBeTruthy();
    expect(api.find("POST", "/discovery/rules/preview")).toHaveLength(0);
    fireEvent.click(within(dialog).getByRole("button", { name: "Create rule" }));
    expect(within(dialog).getByText("A whole number from 0 to 1000.")).toBeTruthy();
    expect(api.find("POST", "/discovery/rules")).toHaveLength(0);

    fireEvent.change(within(dialog).getByLabelText("Order"), { target: { value: "2" } });
    fireEvent.change(within(dialog).getByLabelText("Minimum popularity"), {
      target: { value: "100" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create rule" }));
    await waitFor(() => expect(api.find("POST", "/discovery/rules")).toHaveLength(1));
    const body = api.find("POST", "/discovery/rules")[0]?.body as {
      position: number;
      definition: { match: { min_popularity: number } };
    };
    expect(body.position).toBe(2);
    expect(body.definition.match.min_popularity).toBe(100);
  });

  it("refuses more tags, countries and list entries than the server takes", async () => {
    const api = server({
      "POST /discovery/rules": (c: Call) => ({
        status: 201,
        body: { id: 1, ...(c.body as object), updated_at: 1 },
      }),
    });
    const list = (n: number, f: (i: number) => string) =>
      Array.from({ length: n }, (_, i) => f(i)).join(", ");
    renderApp("/discovery");
    const newRule = await screen.findByRole("button", { name: "+ New rule" }, LOAD);
    await waitFor(() => expect((newRule as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(newRule);
    const dialog = await screen.findByRole("dialog", { name: "New discovery rule" });
    await within(dialog).findByRole("option", { name: "/tv/anime" });
    const field = (label: string) => within(dialog).getByLabelText(label);
    fireEvent.change(field("Name"), { target: { value: "Seasonal TV" } });
    fireEvent.change(field("Sonarr tags"), { target: { value: list(9, (i) => `tag-${i}`) } });
    fireEvent.change(field("Countries"), {
      target: { value: list(17, (i) => `A${String.fromCharCode(65 + i)}`) },
    });
    fireEvent.change(field("Exclude tags"), { target: { value: list(33, (i) => `Tag ${i}`) } });
    fireEvent.change(field("Exclude titles containing"), {
      target: { value: list(33, (i) => `word ${i}`) },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create rule" }));
    expect(within(dialog).getByText("Use at most 8 tags.")).toBeTruthy();
    expect(within(dialog).getByText("Use at most 16 countries.")).toBeTruthy();
    expect(within(dialog).getAllByText("Use at most 32 entries.")).toHaveLength(2);
    expect(field("Exclude titles containing").getAttribute("aria-invalid")).toBe("true");
    expect(api.find("POST", "/discovery/rules")).toHaveLength(0);

    fireEvent.change(field("Sonarr tags"), { target: { value: list(8, (i) => `tag-${i}`) } });
    fireEvent.change(field("Countries"), {
      target: { value: list(16, (i) => `A${String.fromCharCode(65 + i)}`) },
    });
    fireEvent.change(field("Exclude tags"), { target: { value: list(32, (i) => `Tag ${i}`) } });
    fireEvent.change(field("Exclude titles containing"), {
      target: { value: list(32, (i) => `word ${i}`) },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create rule" }));
    await waitFor(() => expect(api.find("POST", "/discovery/rules")).toHaveLength(1));
  });

  it("turns automatic checks on with a partial PATCH", async () => {
    const api = server({
      "PATCH /discovery/settings": (c: Call) => ({
        status: 200,
        body: { ...SETTINGS, ...(c.body as object) },
      }),
    });
    renderApp("/discovery");
    fireEvent.click(await screen.findByLabelText("Check AniList automatically", {}, LOAD));
    await waitFor(() => expect(api.find("PATCH", "/discovery/settings")).toHaveLength(1));
    expect(api.find("PATCH", "/discovery/settings")[0]?.body).toEqual({ discovery_enabled: true });
  });

  it("puts a number back when saving it fails", async () => {
    server({
      "PATCH /discovery/settings": { status: 500, body: apiError("internal", "Try again.") },
    });
    renderApp("/discovery");
    const input = (await screen.findByLabelText("Seasons ahead", {}, LOAD)) as HTMLInputElement;
    fireEvent.change(input, { target: { value: "3" } });
    fireEvent.blur(input);
    expect(await screen.findByText("Try again.")).toBeTruthy();
    expect(input.value).toBe("1");
  });
});
