import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { answerDiscard } from "../../test/discard";
import { useNavigate } from "react-router";
import { describe, expect, it, vi } from "vitest";
import { ui } from "../../components/ui";
import { formatDateTime } from "../../lib/format";
import { instance } from "../../test/fixtures";
import { apiError, mockApi, type Call } from "../../test/mockApi";
import { installEventSource, MockEventSource } from "../../test/mockEventSource";
import { currentLocation, renderApp, renderPage } from "../../test/render";
import {
  formatPartialDate,
  mappingText,
  planText,
  quarters,
  toDefinition,
  toDraft,
  type Candidate,
  type RuleDef,
} from "./model";
import {
  useCandidate,
  useCandidates,
  useDiscoverySettings,
  useDiscoveryStatus,
  useRules,
  useArrOptions,
  useSuggestions,
} from "./queries";
import { DiscoveryPage } from "./DiscoveryPage";
import { ruleErrors } from "./RuleEditor";
import { UpcomingPage } from "./UpcomingPage";
import discovery from "./Discovery.module.css";

// Vitest blanks CSS imports and the project has no Node types, so read stylesheets from disk.
const fs = (await import(/* @vite-ignore */ `node:${"fs"}`)) as {
  readFileSync: (path: string, encoding: "utf8") => string;
};

const ME = { kind: "user", name: "admin" };
// The first render of a lazily loaded page waits for its chunk; give it time under load.
const SONARR = instance({ id: 2, kind: "sonarr", name: "Sonarr" });

function candidate(id: number, title: string, over: Partial<Candidate> = {}): Candidate {
  return {
    anilist_id: id,
    catalog: "anime",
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
    arm: {},
    kometa: {},
    fribb: {},
  },
  lists: [],
  writes_last_24h: 3,
  max_adds_per_day: 25,
  counts: { proposed: 2 },
};

/** What a browser fires on Escape (jsdom has no modal dialogs). */
const pressEscape = (dialog: HTMLElement) =>
  fireEvent(dialog, new Event("cancel", { cancelable: true }));

/** A press on the backdrop lands on the <dialog> itself, outside its box. */
const pressBackdrop = (dialog: HTMLElement) => {
  fireEvent.pointerDown(dialog, { clientX: 5, clientY: 5 });
  fireEvent.click(dialog, { clientX: 5, clientY: 5 });
};

/** The browser's Back button. */
function BackButton() {
  const navigate = useNavigate();
  return <button onClick={() => void navigate(-1)}>Browser back</button>;
}

/** Upcoming on its own, after `before` in the history. */
const renderUpcoming = (path = "/upcoming", before: string[] = []) =>
  renderPage(
    <>
      <BackButton />
      <UpcomingPage />
    </>,
    { path, route: "/upcoming", before },
  );

/** Lets requests started by the last update reach the mock server. */
const settle = () => act(() => new Promise((r) => setTimeout(r, 50)));

const SETTINGS = {
  discovery_enabled: false,
  fetch_interval: 43_200,
  seasons_ahead: 1,
  lookback_days: 14,
  max_pages: 20,
  anilist_rpm: 20,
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
    expect(d.kind).toBe("sonarr");

    // A movie rule keeps its Radarr destination and sends only that.
    const m = toDraft({
      name: "films",
      radarr: { instance_id: 1, root_folder: "/m", quality_profile_id: 6 },
    });
    expect(m.kind).toBe("radarr");
    expect(m.radarr.minimum_availability).toBe("released");
    const sent = toDefinition(m);
    expect(sent.sonarr).toBeUndefined();
    expect(sent.match?.formats).toEqual(["MOVIE"]);
    expect(sent.radarr?.instance_id).toBe(1);
    // Switched to shows, it sends Sonarr and the show formats.
    const shows = toDefinition({ ...m, kind: "sonarr" });
    expect(shows.radarr).toBeUndefined();
    expect(shows.match?.formats).toEqual(["TV", "ONA"]);
    expect(planText({ kind: "add_movie", tmdb_id: 7 })).toBe("Add movie (TMDB 7)");
    expect(
      mappingText({ tvdb_id: null, season: null, tmdb_id: 7, via: "arm", confidence: "confirmed" }),
    ).toBe("TMDB 7");
  });

  it("counts rule names and list entries in characters, as the server does", () => {
    const d = toDraft({
      name: "x",
      sonarr: { instance_id: 2, root_folder: "/tv", quality_profile_id: 4 },
    });
    // 40 emoji are 80 UTF-16 units but 40 characters: the server takes them.
    const emoji = "📺".repeat(40);
    expect(ruleErrors({ ...d, name: emoji }).name).toBeUndefined();
    expect(ruleErrors({ ...d, name: "a".repeat(65) }).name).toBe("Use 1–64 characters.");
    const titles = ruleErrors({ ...d, match: { ...d.match, title_exclude: [emoji] } });
    expect(Object.values(titles)).not.toContain("Entries are at most 64 characters.");
  });
});

describe("discovery queries", () => {
  it("cancel their requests once nothing on screen reads them any more", async () => {
    const seen: Request[] = [];
    vi.stubGlobal("fetch", (r: Request) => {
      seen.push(r);
      return new Promise<Response>(() => {});
    });
    function Readers() {
      useDiscoveryStatus();
      useCandidates({ state: "proposed" });
      useCandidate(1);
      useRules();
      useDiscoverySettings();
      useArrOptions("sonarr", 2);
      useSuggestions(1, 2, true);
      return null;
    }
    const view = renderPage(<Readers />);
    const paths = [
      "/discovery/status",
      "/discovery/candidates",
      "/discovery/candidates/1",
      "/discovery/rules",
      "/discovery/settings",
      "/discovery/sonarr/2/options",
      "/discovery/candidates/1/tvdb-suggestions",
    ];
    const requests = () =>
      paths.map((p) => seen.find((r) => new URL(r.url).pathname.endsWith(`/api/v1${p}`)));
    await waitFor(() => expect(requests().every(Boolean)).toBe(true));
    expect(requests().map((r) => r?.signal.aborted)).toEqual(paths.map(() => false));
    view.unmount();
    expect(requests().map((r) => r?.signal.aborted)).toEqual(paths.map(() => true));
  });
});

/** The mock server, except that requests for `path` never get an answer. */
function holding(path: string, extra = {}) {
  const api = server(extra);
  vi.stubGlobal("fetch", (r: Request) =>
    new URL(r.url).pathname.endsWith(`/api/v1${path}`)
      ? new Promise<Response>(() => {})
      : api.fetch(r),
  );
  return api;
}

/** The status a first load announces, once it has filled in. */
const loading = async (label: string) =>
  (await screen.findByText(label)).closest('[role="status"]');

describe("loading states", () => {
  it("announce what loads on Upcoming, in the drawer and on Discovery", async () => {
    holding("/discovery/candidates");
    const page = renderUpcoming();
    expect(await loading("Loading titles…")).toBeTruthy();
    page.unmount();

    holding("/discovery/candidates/1");
    const drawer = renderUpcoming("/upcoming?show=1");
    expect(await loading("Loading the title…")).toBeTruthy();
    drawer.unmount();

    holding("/discovery/rules");
    renderApp("/discovery");
    expect(await loading("Loading rules…")).toBeTruthy();
  });
});

/** The exact time a relative one inside `el` carries. */
const exactTime = (el: Element | null) => el?.querySelector("time")?.title;

describe("wording", () => {
  it("puts the API's codes into words on Upcoming and in the drawer", async () => {
    server({
      "GET /discovery/status": {
        status: 200,
        body: {
          ...STATUS,
          writes_last_24h: 1_200,
          max_adds_per_day: 2_500,
          last_run: { ...STATUS.last_run, outcome: "truncated" },
        },
      },
      "GET /discovery/candidates": {
        status: 200,
        body: {
          items: [
            candidate(1, "Alpha Show"),
            candidate(2, "Beta Show", { source: "tvmaze", episodes: 1 }),
          ],
          next_cursor: null,
        },
      },
      "GET /discovery/candidates/{id}": {
        status: 200,
        body: {
          ...candidate(1, "Alpha Show"),
          synonyms: [],
          prequels: [],
          trace: [],
          evidence: {},
        },
      },
    });
    renderUpcoming("/upcoming?show=1");
    expect(await screen.findByText("Last check cut short")).toBeTruthy();
    expect(
      screen.getByText(/1,200 of 2,500 Sonarr and Radarr changes in the last 24 hours/),
    ).toBeTruthy();
    expect(screen.getByText("Via TVmaze (series)")).toBeTruthy();
    expect(screen.getByText(/12 episodes · Madhouse · 50,000 AniList users/)).toBeTruthy();
    expect(screen.getByText(/TV · 1 episode · Madhouse$/)).toBeTruthy();
    expect(screen.getByRole("link", { name: "Rules and settings" })).toBeTruthy();
    const sheet = await screen.findByRole("dialog", { name: "Alpha Show" });
    expect(await within(sheet).findByText("TVDB 400001 · S1 · From ARM · Confirmed")).toBeTruthy();
  });
});

describe("relative times", () => {
  it("links to MyAnimeList from the drawer when the show has an id there", async () => {
    server({
      "GET /discovery/candidates/{id}": {
        status: 200,
        body: {
          ...candidate(1, "Alpha Show", { mal_id: 63816 }),
          synonyms: [],
          prequels: [],
          trace: [],
          evidence: {},
        },
      },
    });
    renderUpcoming("/upcoming?show=1");
    const sheet = await screen.findByRole("dialog", { name: "Alpha Show" });
    const link = await within(sheet).findByRole("link", { name: "Open on MyAnimeList ↗" });
    expect(link.getAttribute("href")).toBe("https://myanimelist.net/anime/63816");
    expect(link.getAttribute("rel")).toBe("noopener noreferrer");
  });

  it("carry the exact time on Upcoming, in the drawer and on Discovery", async () => {
    server({
      "GET /discovery/status": {
        status: 200,
        body: {
          ...STATUS,
          sources: {
            ...STATUS.sources,
            tvmaze: { last_error: "source_rate_limited", last_error_at: 1_700_000_900 },
            // A code this page has no words for yet is still readable.
            wikidata: { last_error: "some_new_code", last_error_at: 1_700_000_900 },
          },
          lists: [{ name: "ARM", entries: 1234, fetched_at: 1_700_000_500, stale: false }],
        },
      },
      "GET /discovery/candidates/{id}": {
        status: 200,
        body: {
          ...candidate(1, "Alpha Show"),
          synonyms: [],
          prequels: [],
          trace: [],
          evidence: {},
        },
      },
    });
    const page = renderUpcoming("/upcoming?show=1");
    expect(exactTime(await screen.findByText(/^Last checked/))).toBe(formatDateTime(1_700_000_000));
    expect(exactTime(screen.getByText(/^Next check/))).toBe(formatDateTime(1_700_040_000));
    const sheet = await screen.findByRole("dialog", { name: "Alpha Show" });
    expect(exactTime(await within(sheet).findByText(/^Updated/))).toBe(
      formatDateTime(1_700_000_000),
    );
    page.unmount();

    renderApp("/discovery");
    const anilist = (await screen.findByText("AniList")).closest("tr");
    expect(exactTime(anilist)).toBe(formatDateTime(1_700_000_000));
    expect(exactTime(screen.getByText(/^Rate limited/))).toBe(formatDateTime(1_700_000_900));
    expect(screen.getByText(/^some new code/)).toBeTruthy();
    expect(exactTime(screen.getByText(/entries, fetched/))).toBe(formatDateTime(1_700_000_500));
  });
});

describe("upcoming page", () => {
  it("offers Add only for what can still be added", async () => {
    const added = candidate(3, "Gamma Show");
    server({
      "GET /discovery/candidates": {
        status: 200,
        body: {
          items: [
            { ...added, decision: { ...added.decision, state: "added" } },
            candidate(4, "Delta Show"),
          ],
          next_cursor: null,
        },
      },
    });
    renderApp("/upcoming");
    fireEvent.click(await screen.findByLabelText("Select Gamma Show"));
    const bar = screen.getByRole("region", { name: "Selection" });
    expect(within(bar).queryByRole("button", { name: /^Add to/ })).toBeNull();
    fireEvent.click(screen.getByLabelText("Select Delta Show"));
    expect(within(bar).getByRole("button", { name: "Add to Sonarr" })).toBeTruthy();
    // The question counts only what can still be added, not every ticked show.
    fireEvent.click(within(bar).getByRole("button", { name: "Add to Sonarr" }));
    expect(await screen.findByRole("alertdialog", { name: "Add 1 title to Sonarr?" })).toBeTruthy();
  });

  it("lists proposals and approves the selected ones in one call", async () => {
    const api = server();
    renderApp("/upcoming");
    expect(await screen.findByRole("button", { name: "Alpha Show" })).toBeTruthy();
    expect(api.find("GET", "/discovery/candidates")[0]?.url.searchParams.get("state")).toBe(
      "proposed",
    );
    expect(screen.getAllByText("Plan: Add series (TVDB 400001)")).toHaveLength(1);
    fireEvent.click(screen.getByLabelText("Select Alpha Show"));
    fireEvent.click(screen.getByLabelText("Select Beta Show"));
    const bar = screen.getByRole("region", { name: "Selection" });
    expect(within(bar).getByText("2 selected")).toBeTruthy();
    fireEvent.click(within(bar).getByRole("button", { name: "Add to Sonarr" }));
    // It writes to the *arr, so it asks first, as the bulk actions on Downloads do.
    const asked = await screen.findByRole("alertdialog", { name: "Add 2 titles to Sonarr?" });
    expect(api.find("POST", "/discovery/actions")).toHaveLength(0);
    fireEvent.click(within(asked).getByRole("button", { name: "Add to Sonarr" }));
    await waitFor(() => expect(api.find("POST", "/discovery/actions")).toHaveLength(1));
    expect(api.find("POST", "/discovery/actions")[0]?.body).toEqual({
      action: "approve",
      ids: [1, 2],
    });
    await waitFor(() => expect(screen.queryByRole("region", { name: "Selection" })).toBeNull());
    // Said where the bar was.
    expect((await screen.findByText("Approved 2 titles.")).getAttribute("role")).toBe("status");
  });

  it("says which shows a bulk action left alone, until the view changes", async () => {
    server({
      "POST /discovery/actions": { status: 200, body: { affected: [1], skipped: [2] } },
    });
    renderApp("/upcoming");
    await screen.findByRole("button", { name: "Alpha Show" });
    fireEvent.click(screen.getByLabelText(/Select all shown/));
    fireEvent.click(screen.getByRole("button", { name: "Reject" }));
    expect(
      await screen.findByText(/^Rejected 1 title\. 1 left as they are: their state/),
    ).toBeTruthy();
    fireEvent.click(screen.getByRole("tab", { name: "Added" }));
    await waitFor(() => expect(screen.queryByText(/Rejected 1 title/)).toBeNull());
  });

  it("checks now", async () => {
    const api = server({ "POST /discovery/run": { status: 202 } });
    renderUpcoming();
    await screen.findByRole("button", { name: "Alpha Show" });
    fireEvent.click(screen.getByRole("button", { name: "Check now" }));
    await waitFor(() => expect(api.find("POST", "/discovery/run")).toHaveLength(1));
  });

  it("keeps focus on the list when the selection bar goes with its focused button", async () => {
    server();
    renderUpcoming();
    await screen.findByRole("button", { name: "Alpha Show" });
    const selectAll = screen.getByLabelText(/Select all shown/);
    // Clear leaves the list as it was: focus goes to its select-all.
    fireEvent.click(screen.getByLabelText("Select Alpha Show"));
    const clear = screen.getByRole("button", { name: "Clear selection" });
    clear.focus();
    fireEvent.click(clear);
    expect(screen.queryByRole("region", { name: "Selection" })).toBeNull();
    await waitFor(() => expect(document.activeElement).toBe(selectAll));
    // An action's result is said where the bar was, and focus goes there.
    fireEvent.click(screen.getByLabelText("Select Beta Show"));
    const reject = screen.getByRole("button", { name: "Reject" });
    reject.focus();
    fireEvent.click(reject);
    const note = await screen.findByText("Rejected 1 title.");
    await waitFor(() => expect(document.activeElement).toBe(note));
  });

  it("does not bring an old result back when a new selection is cleared", async () => {
    server();
    renderUpcoming();
    await screen.findByRole("button", { name: "Alpha Show" });
    fireEvent.click(screen.getByLabelText("Select Beta Show"));
    fireEvent.click(screen.getByRole("button", { name: "Reject" }));
    expect(await screen.findByText("Rejected 1 title.")).toBeTruthy();
    fireEvent.click(screen.getByLabelText("Select Alpha Show"));
    fireEvent.click(screen.getByRole("button", { name: "Clear selection" }));
    expect(screen.queryByRole("region", { name: "Selection" })).toBeNull();
    expect(screen.queryByText("Rejected 1 title.")).toBeNull();
  });

  it("says how many shows changed before a later part failed", async () => {
    const many = Array.from({ length: 250 }, (_, i) => candidate(i + 1, `Show ${i + 1}`));
    server({
      "GET /discovery/candidates": { status: 200, body: { items: many, next_cursor: null } },
      "POST /discovery/actions": (c: Call) =>
        (c.body as { ids: number[] }).ids.length === 200
          ? { status: 200, body: { affected: (c.body as { ids: number[] }).ids, skipped: [] } }
          : { status: 500, body: apiError("internal", "Try again.", "req-9") },
    });
    renderApp("/upcoming");
    await screen.findByRole("button", { name: "Show 1" });
    fireEvent.click(screen.getByLabelText(/Select all shown/));
    fireEvent.click(screen.getByRole("button", { name: "Add to Sonarr" }));
    fireEvent.click(
      within(await screen.findByRole("alertdialog")).getByRole("button", {
        name: "Add to Sonarr",
      }),
    );
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Try again. 200 shows changed before this failed.");
    expect(alert.textContent).toContain("req-9");
  });

  /** The mock server, except that bulk actions wait for `release` before they answer. */
  function heldActions(extra = {}) {
    const api = server(extra);
    let release = () => {};
    const held = new Promise<void>((r) => (release = r));
    vi.stubGlobal("fetch", async (r: Request) => {
      if (r.method === "POST") await held;
      return api.fetch(r);
    });
    return { api, release: () => release() };
  }

  /** Rejects Alpha Show and changes the format while the action runs. */
  async function rejectThenFilter() {
    await screen.findByRole("button", { name: "Alpha Show" });
    fireEvent.click(screen.getByLabelText("Select Alpha Show"));
    fireEvent.click(screen.getByRole("button", { name: "Reject" }));
    await waitFor(() =>
      expect(screen.getByRole<HTMLButtonElement>("button", { name: "Reject" }).disabled).toBe(true),
    );
    fireEvent.change(screen.getByLabelText("Format"), { target: { value: "ONA" } });
    await waitFor(() => expect(screen.queryByRole("region", { name: "Selection" })).toBeNull());
  }

  it("still tells a bulk action's failure after the filters changed", async () => {
    const { release } = heldActions({
      "POST /discovery/actions": {
        status: 500,
        body: apiError("internal", "Try again.", "req-7"),
      },
    });
    renderApp("/upcoming");
    await rejectThenFilter();
    release();
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Try again.");
    expect(alert.textContent).toContain("req-7");
  });

  it("keeps shows ticked while an earlier bulk action ran", async () => {
    const { api, release } = heldActions();
    renderApp("/upcoming");
    await rejectThenFilter();
    fireEvent.click(await screen.findByLabelText("Select Beta Show"));
    release();
    await waitFor(() => expect(api.find("POST", "/discovery/actions")).toHaveLength(1));
    await settle();
    const bar = screen.getByRole("region", { name: "Selection" });
    expect(within(bar).getByText("1 selected")).toBeTruthy();
    expect(screen.getByLabelText<HTMLInputElement>("Select Beta Show").checked).toBe(true);
  });

  it("sends a selection larger than the server's 200-id limit in parts", async () => {
    const many = Array.from({ length: 250 }, (_, i) => candidate(i + 1, `Show ${i + 1}`));
    const api = server({
      "GET /discovery/candidates": { status: 200, body: { items: many, next_cursor: null } },
    });
    renderApp("/upcoming");
    expect(await screen.findByRole("button", { name: "Show 1" })).toBeTruthy();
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

  it("shows a failed Load more at its button and keeps the list", async () => {
    const api = server({
      "GET /discovery/candidates": (c: Call) =>
        c.url.searchParams.has("cursor")
          ? { status: 500, body: apiError("internal", "Try again.", "req-5") }
          : { status: 200, body: { items: [candidate(1, "Alpha Show")], next_cursor: "c2" } },
    });
    renderApp("/upcoming");
    await screen.findByRole("button", { name: "Alpha Show" });
    const more = screen.getByRole("button", { name: "Load more" });
    fireEvent.click(more);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Try again.");
    expect(alert.textContent).toContain("req-5");
    expect(screen.queryByText("Could not load this")).toBeNull();
    expect(screen.getByRole("button", { name: "Alpha Show" })).toBeTruthy();
    // Right after the button, not at the top of the page.
    expect(more.compareDocumentPosition(alert) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    fireEvent.click(more);
    await waitFor(() =>
      expect(
        api.find("GET", "/discovery/candidates").filter((c) => c.url.searchParams.has("cursor")),
      ).toHaveLength(2),
    );
  });

  it("clears the search and filters from an empty view, keeping the view", async () => {
    const api = server({
      "GET /discovery/candidates": (c: Call) => ({
        status: 200,
        body: {
          items: c.url.searchParams.has("q") ? [] : [candidate(1, "Alpha Show")],
          next_cursor: null,
        },
      }),
    });
    renderUpcoming("/upcoming?view=done&q=zzz&format=ONA");
    const empty = await screen.findByText(/matches the search and filters/);
    // A filtered list says nothing matches, not that the view is empty.
    expect(screen.getByText("Nothing matches")).toBeTruthy();
    expect(screen.queryByText("Nothing here")).toBeNull();
    fireEvent.click(
      within(empty.parentElement as HTMLElement).getByRole("button", { name: "Clear filters" }),
    );
    await waitFor(() => expect(currentLocation()).toBe("/upcoming?view=done"));
    expect(await screen.findByRole("button", { name: "Alpha Show" })).toBeTruthy();
    expect(screen.getByLabelText<HTMLInputElement>("Search titles").value).toBe("");
    const last = api.find("GET", "/discovery/candidates").at(-1)?.url.searchParams;
    expect(last?.has("q") || last?.has("format")).toBe(false);
  });

  it("drops control characters from a search in the URL, as the server refuses them", async () => {
    const api = server({
      "GET /discovery/candidates": { status: 200, body: { items: [], next_cursor: null } },
    });
    renderUpcoming("/upcoming?q=al%09pha%0A");
    await waitFor(() =>
      expect(api.find("GET", "/discovery/candidates").at(-1)?.url.searchParams.get("q")).toBe(
        "alpha",
      ),
    );
  });

  it("switches views and filters through the URL", async () => {
    const api = server();
    renderApp("/upcoming");
    await screen.findByRole("button", { name: "Alpha Show" });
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

  it("searches once the typing settles, without clearing the selection before", async () => {
    const api = server();
    renderApp("/upcoming");
    await screen.findByRole("button", { name: "Alpha Show" });
    fireEvent.click(screen.getByLabelText("Select Alpha Show"));
    const box = screen.getByLabelText("Search titles");
    for (const text of ["a", "al", "alp"]) fireEvent.change(box, { target: { value: text } });
    // Typing alone neither searches nor drops the selection.
    expect(screen.getByRole("region", { name: "Selection" })).toBeTruthy();
    const searched = () =>
      api.find("GET", "/discovery/candidates").filter((c) => c.url.searchParams.has("q"));
    await waitFor(() => expect(searched()).toHaveLength(1));
    expect(searched()[0]?.url.searchParams.get("q")).toBe("alp");
    await settle();
    expect(searched()).toHaveLength(1);
  });

  it("keeps the list in place while a search loads", async () => {
    const api = server();
    let release = () => {};
    const held = new Promise<void>((r) => (release = r));
    let searching = false;
    vi.stubGlobal("fetch", async (r: Request) => {
      if (new URL(r.url).searchParams.has("q")) {
        searching = true;
        await held;
      }
      return api.fetch(r);
    });
    renderApp("/upcoming");
    await screen.findByRole("button", { name: "Alpha Show" });
    fireEvent.change(screen.getByLabelText("Search titles"), { target: { value: "beta" } });
    await waitFor(() => expect(searching).toBe(true));
    expect(screen.getByRole("button", { name: "Alpha Show" })).toBeTruthy();
    release();
    await waitFor(() =>
      expect(api.find("GET", "/discovery/candidates").at(-1)?.url.searchParams.get("q")).toBe(
        "beta",
      ),
    );
  });

  it("acts only on shows still listed once a new view or search loaded", async () => {
    const api = server({
      "GET /discovery/candidates": (c: Call) => ({
        status: 200,
        body: {
          items: c.url.searchParams.has("q")
            ? [candidate(2, "Beta Show")]
            : [candidate(1, "Alpha Show"), candidate(2, "Beta Show")],
          next_cursor: null,
        },
      }),
    });
    let release = () => {};
    const held = new Promise<void>((r) => (release = r));
    let searching = false;
    vi.stubGlobal("fetch", async (r: Request) => {
      const query = new URL(r.url).searchParams;
      if (query.has("q") || (query.has("state") && query.get("state") !== "proposed")) {
        searching ||= query.has("q");
        await held;
      }
      return api.fetch(r);
    });
    renderApp("/upcoming");
    await screen.findByRole("button", { name: "Alpha Show" });
    // Another view loads in its own tab, not under this one's rows.
    fireEvent.click(screen.getByRole("tab", { name: "Added" }));
    expect(await screen.findByText("Loading titles…")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Alpha Show" })).toBeNull();
    fireEvent.click(screen.getByRole("tab", { name: "To review" }));
    await screen.findByRole("button", { name: "Alpha Show" });
    // A search keeps the rows in place; one ticked meanwhile and then gone is not acted on.
    fireEvent.change(screen.getByLabelText("Search titles"), { target: { value: "beta" } });
    await waitFor(() => expect(searching).toBe(true));
    fireEvent.click(screen.getByLabelText("Select Alpha Show"));
    release();
    await waitFor(() => expect(screen.queryByRole("button", { name: "Alpha Show" })).toBeNull());
    expect(screen.queryByRole("region", { name: "Selection" })).toBeNull();
    fireEvent.click(screen.getByLabelText("Select Beta Show"));
    const bar = screen.getByRole("region", { name: "Selection" });
    expect(within(bar).getByText("1 selected")).toBeTruthy();
    fireEvent.click(within(bar).getByRole("button", { name: "Reject" }));
    await waitFor(() => expect(api.find("POST", "/discovery/actions")).toHaveLength(1));
    expect(api.find("POST", "/discovery/actions")[0]?.body).toEqual({
      action: "reject",
      ids: [2],
    });
  });

  it("keeps the search box in step with the URL", async () => {
    const api = server();
    renderApp("/upcoming?q=alpha");
    await screen.findByRole("button", { name: "Alpha Show" });
    expect(api.find("GET", "/discovery/candidates")[0]?.url.searchParams.get("q")).toBe("alpha");
    const box = screen.getByLabelText<HTMLInputElement>("Search titles");
    expect(box.value).toBe("alpha");
    fireEvent.click(screen.getAllByRole("link", { name: /^Upcoming\b/ })[0] as HTMLElement);
    await waitFor(() => expect(box.value).toBe(""));
    await waitFor(() =>
      expect(api.find("GET", "/discovery/candidates").at(-1)?.url.searchParams.has("q")).toBe(
        false,
      ),
    );
  });

  it("steps back through filters but not through views", async () => {
    server();
    renderUpcoming("/upcoming", ["/dashboard"]);
    await screen.findByRole("button", { name: "Alpha Show" });
    const season = screen.getByLabelText<HTMLSelectElement>("Season");
    const second = within(season).getAllByRole<HTMLOptionElement>("option")[2]?.value ?? "";
    fireEvent.change(season, { target: { value: second } });
    await waitFor(() => expect(currentLocation()).toBe(`/upcoming?season=${second}`));
    fireEvent.click(screen.getByRole("button", { name: "Browser back" }));
    await waitFor(() => expect(currentLocation()).toBe("/upcoming"));
    expect(season.value).toBe("");

    fireEvent.click(screen.getByRole("tab", { name: "Added" }));
    await waitFor(() => expect(currentLocation()).toBe("/upcoming?view=done"));
    fireEvent.click(screen.getByRole("button", { name: "Browser back" }));
    await waitFor(() => expect(currentLocation()).toBe("/dashboard"));
  });

  it("only takes a format from the URL that the filter offers", async () => {
    const api = server();
    const page = renderUpcoming("/upcoming?format=ONA&season=1999-1&view=nope");
    await screen.findByRole("button", { name: "Alpha Show" });
    const first = api.find("GET", "/discovery/candidates")[0]?.url.searchParams;
    expect(first?.get("format")).toBe("ONA");
    expect(first?.get("state")).toBe("proposed");
    expect(first?.has("from")).toBe(false);
    page.unmount();
    renderUpcoming("/upcoming?format=%3Cscript%3E");
    await waitFor(() => expect(api.find("GET", "/discovery/candidates")).toHaveLength(2));
    expect(api.find("GET", "/discovery/candidates")[1]?.url.searchParams.has("format")).toBe(false);
  });

  it("keeps the open show in the URL, and Back closes it", async () => {
    server({
      "GET /discovery/candidates/{id}": (_c: Call, p: Record<string, string>) => ({
        status: 200,
        body: {
          ...candidate(Number(p.id), Number(p.id) === 1 ? "Alpha Show" : "Beta Show"),
          synonyms: [],
          prequels: [],
          trace: [],
          evidence: {},
        },
      }),
    });
    const page = renderUpcoming("/upcoming?season=x", ["/dashboard"]);
    fireEvent.click(await screen.findByRole("button", { name: "Alpha Show" }));
    await waitFor(() => expect(currentLocation()).toBe("/upcoming?season=x&show=1"));
    expect(await screen.findByRole("dialog", { name: "Alpha Show" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Browser back" }));
    await waitFor(() => expect(currentLocation()).toBe("/upcoming?season=x"));
    expect(screen.queryByRole("dialog")).toBeNull();
    page.unmount();

    // A link opens it directly; closing it then stays on Upcoming.
    renderUpcoming("/upcoming?show=2", ["/dashboard"]);
    const sheet = await screen.findByRole("dialog", { name: "Beta Show" });
    fireEvent.click(within(sheet).getByRole("button", { name: "Close details" }));
    await waitFor(() => expect(currentLocation()).toBe("/upcoming"));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("still closes a show with Back when a search settled after it opened", async () => {
    server({
      "GET /discovery/candidates/{id}": {
        status: 200,
        body: {
          ...candidate(1, "Alpha Show"),
          synonyms: [],
          prequels: [],
          trace: [],
          evidence: {},
        },
      },
    });
    renderUpcoming("/upcoming", ["/dashboard"]);
    const row = await screen.findByRole("button", { name: "Alpha Show" });
    fireEvent.change(screen.getByLabelText("Search titles"), { target: { value: "alp" } });
    fireEvent.click(row);
    await waitFor(() => expect(currentLocation()).toBe("/upcoming?show=1&q=alp"));
    const sheet = await screen.findByRole("dialog", { name: "Alpha Show" });
    fireEvent.click(within(sheet).getByRole("button", { name: "Close details" }));
    // Back to the list as it was when the show opened, and no entry left behind.
    await waitFor(() => expect(currentLocation()).toBe("/upcoming"));
    fireEvent.click(screen.getByRole("button", { name: "Browser back" }));
    await waitFor(() => expect(currentLocation()).toBe("/dashboard"));
  });

  it("ignores a show id in the URL that is not one", async () => {
    const api = server();
    renderUpcoming("/upcoming?show=1e400");
    await screen.findByRole("button", { name: "Alpha Show" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(api.calls.some((c) => c.path.startsWith("/discovery/candidates/"))).toBe(false);
  });

  it("offers every season the discovery window can reach", async () => {
    server();
    renderApp("/upcoming");
    await screen.findByRole("button", { name: "Alpha Show" });
    const season = screen.getByLabelText("Season");
    // All seasons, the current one and four ahead (the largest "Seasons ahead").
    expect(within(season).getAllByRole("option")).toHaveLength(6);
  });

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
  const SUGGESTIONS = {
    status: 200,
    body: [
      { tvdb_id: 430010, title: "Conflicted Show", year: 2027, in_library: false, seasons: 1 },
    ],
  };
  /** One show, a mapping conflict, with its detail and TVDB suggestions. */
  const conflictServer = (extra = {}) =>
    server({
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
      "GET /discovery/candidates/{id}/tvdb-suggestions": SUGGESTIONS,
      ...extra,
    });

  it("counts one episode or season as one", async () => {
    const special = { ...conflict, format: "SPECIAL", episodes: 1 };
    conflictServer({
      "GET /discovery/candidates": { status: 200, body: { items: [special], next_cursor: null } },
      "GET /discovery/candidates/{id}": {
        status: 200,
        body: { ...special, synonyms: [], prequels: [], trace: [], evidence: {} },
      },
    });
    renderApp("/upcoming");
    const title = await screen.findByRole("button", { name: "Conflicted Show" });
    expect(screen.getByText(/ · 1 episode · /)).toBeTruthy();
    fireEvent.click(title);
    const sheet = await screen.findByRole("dialog");
    expect(await within(sheet).findByText(/ · 1 episode$/)).toBeTruthy();
    fireEvent.click(within(sheet).getByRole("button", { name: "Find on TVDB by title" }));
    expect(await within(sheet).findByText("TVDB 430010 · 1 season")).toBeTruthy();
  });

  it("offers no mapping for a show already in Sonarr", async () => {
    const added = { ...conflict, decision: { ...conflict.decision, state: "added", reason: null } };
    conflictServer({
      "GET /discovery/candidates": { status: 200, body: { items: [added], next_cursor: null } },
      "GET /discovery/candidates/{id}": {
        status: 200,
        body: { ...added, synonyms: [], prequels: [], trace: [], evidence: {} },
      },
    });
    renderApp("/upcoming");
    fireEvent.click(await screen.findByRole("button", { name: "Conflicted Show" }));
    const sheet = await screen.findByRole("dialog");
    expect(await within(sheet).findByRole("button", { name: "Reset" })).toBeTruthy();
    expect(within(sheet).queryByLabelText("TVDB id")).toBeNull();
  });

  it("moves between views with the arrow keys", async () => {
    const api = server();
    renderApp("/upcoming");
    await screen.findByRole("button", { name: "Alpha Show" });
    const review = screen.getByRole("tab", { name: "To review" });
    review.focus();
    fireEvent.keyDown(screen.getByRole("tablist", { name: "Show" }), { key: "ArrowRight" });
    const added = screen.getByRole("tab", { name: "Added" });
    await waitFor(() => expect(document.activeElement).toBe(added));
    expect(added.getAttribute("aria-selected")).toBe("true");
    expect(screen.getAllByRole("tab").map((t) => t.tabIndex)).toEqual([-1, 0, -1, -1, -1, -1]);
    expect(screen.getByRole("tabpanel", { name: "Added" })).toBeTruthy();
    await waitFor(() =>
      expect(api.find("GET", "/discovery/candidates").at(-1)?.url.searchParams.get("state")).toBe(
        "approved,adding,added,season_monitored",
      ),
    );
  });

  it("maps a conflict by hand from a TVDB suggestion", async () => {
    const api = conflictServer();
    renderApp("/upcoming");
    fireEvent.click(await screen.findByRole("button", { name: "Conflicted Show" }));
    const sheet = await screen.findByRole("dialog");
    expect(await within(sheet).findByText(/Sources disagree/)).toBeTruthy();
    // An id past the server's range (`i32::MAX`) is not offered.
    fireEvent.change(within(sheet).getByLabelText("TVDB id"), { target: { value: "3000000000" } });
    expect(within(sheet).getByRole("button", { name: "Use this mapping" })).toHaveProperty(
      "disabled",
      true,
    );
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
    // The show is refetched; the TVDB lookup (one a second, server-side) is not repeated.
    await waitFor(() =>
      expect(api.find("GET", "/discovery/candidates/3").length).toBeGreaterThan(1),
    );
    await settle();
    expect(api.find("GET", "/discovery/candidates/3/tvdb-suggestions")).toHaveLength(1);
  });

  it("maps a film to TMDB from a Radarr suggestion and adds it to Radarr", async () => {
    const film = candidate(4, "Fresh Film", {
      format: "MOVIE",
      episodes: 1,
      mapping: { tvdb_id: null, season: null, tmdb_id: null, via: "none", confidence: "unmapped" },
      decision: {
        state: "unmapped",
        reason: null,
        rule_id: 1,
        instance_id: 1,
        plan: null,
        sonarr_series_id: null,
        radarr_movie_id: null,
        warnings: [],
        updated_at: 1,
      },
    });
    const api = server({
      "GET /discovery/candidates": { status: 200, body: { items: [film], next_cursor: null } },
      "GET /discovery/candidates/{id}": {
        status: 200,
        body: {
          ...film,
          synonyms: [],
          prequels: [],
          trace: [],
          evidence: { movie: { manual: null, arm: null, fribb: null } },
        },
      },
      "GET /discovery/candidates/{id}/tmdb-suggestions": {
        status: 200,
        body: [{ tmdb_id: 940001, title: "Fresh Film", year: 2027, in_library: false }],
      },
    });
    renderApp("/upcoming");
    expect(await screen.findByText("Unmapped")).toBeTruthy();
    fireEvent.click(await screen.findByRole("button", { name: "Fresh Film" }));
    const sheet = await screen.findByRole("dialog");
    expect(await within(sheet).findByRole("heading", { name: "TMDB mapping" })).toBeTruthy();
    expect(within(sheet).queryByRole("button", { name: "Find on TVDB by title" })).toBeNull();
    fireEvent.click(within(sheet).getByRole("button", { name: "Find on TMDB by title" }));
    fireEvent.click(await within(sheet).findByRole("button", { name: "Fresh Film (2027)" }));
    // The lookup goes to the Radarr instance (id 1), not the Sonarr one.
    expect(
      api
        .find("GET", "/discovery/candidates/4/tmdb-suggestions")[0]
        ?.url.searchParams.get("instance_id"),
    ).toBe("1");
    expect((within(sheet).getByLabelText("TMDB movie id") as HTMLInputElement).value).toBe(
      "940001",
    );
    fireEvent.click(within(sheet).getByRole("button", { name: "Use this mapping" }));
    await waitFor(() => expect(api.find("POST", "/discovery/actions")).toHaveLength(1));
    expect(api.find("POST", "/discovery/actions")[0]?.body).toEqual({
      action: "map",
      ids: [4],
      tmdb_id: 940001,
    });
  });

  it("offers to add a planned film to Radarr", async () => {
    const film = candidate(4, "Planned Film", {
      format: "MOVIE",
      mapping: {
        tvdb_id: null,
        season: null,
        tmdb_id: 916224,
        via: "arm",
        confidence: "confirmed",
      },
      decision: {
        state: "proposed",
        reason: null,
        rule_id: 1,
        instance_id: 1,
        plan: { kind: "add_movie", tmdb_id: 916224 },
        sonarr_series_id: null,
        radarr_movie_id: null,
        warnings: [],
        updated_at: 1,
      },
    });
    const api = server({
      "GET /discovery/candidates": { status: 200, body: { items: [film], next_cursor: null } },
      "GET /discovery/candidates/{id}": {
        status: 200,
        body: {
          ...film,
          synonyms: [],
          prequels: [],
          trace: [],
          evidence: { movie: { manual: null, arm: 916224, fribb: null } },
        },
      },
    });
    renderApp("/upcoming");
    expect(await screen.findByText("Plan: Add movie (TMDB 916224)")).toBeTruthy();
    expect(screen.getByText("TMDB 916224")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Planned Film" }));
    const sheet = await screen.findByRole("dialog");
    expect(await within(sheet).findByText("TMDB 916224 · From ARM · Confirmed")).toBeTruthy();
    expect(within(sheet).getByText("ARM: TMDB 916224")).toBeTruthy();
    expect(within(sheet).queryByRole("button", { name: "Use this mapping" })).toBeNull();
    fireEvent.click(within(sheet).getByRole("button", { name: "Add to Radarr" }));
    await waitFor(() => expect(api.find("POST", "/discovery/actions")).toHaveLength(1));
    expect(api.find("POST", "/discovery/actions")[0]?.body).toEqual({
      action: "approve",
      ids: [4],
    });
  });

  it("marks a native title with the language of the show's country", async () => {
    const korean = candidate(5, "Solo Leveling", {
      country: "KR",
      titles: {
        romaji: "Na Honjaman Level Up",
        english: "Solo Leveling",
        native: "나 혼자만 레벨업",
      },
    });
    server({
      "GET /discovery/candidates": { status: 200, body: { items: [korean], next_cursor: null } },
      "GET /discovery/candidates/{id}": {
        status: 200,
        body: { ...korean, synonyms: [], prequels: [], trace: [], evidence: {} },
      },
    });
    renderApp("/upcoming");
    fireEvent.click(await screen.findByRole("button", { name: "Solo Leveling" }));
    const sheet = await screen.findByRole("dialog");
    expect((await within(sheet).findByText("나 혼자만 레벨업")).getAttribute("lang")).toBe("ko");
  });

  it("cancels an approval from the drawer", async () => {
    const queued = candidate(4, "Queued Show");
    const approved = {
      ...queued,
      decision: queued.decision && { ...queued.decision, state: "approved" as const },
    };
    const api = server({
      "GET /discovery/candidates": { status: 200, body: { items: [approved], next_cursor: null } },
      "GET /discovery/candidates/{id}": {
        status: 200,
        body: { ...approved, synonyms: [], prequels: [], trace: [], evidence: {} },
      },
    });
    renderApp("/upcoming");
    fireEvent.click(await screen.findByRole("button", { name: "Queued Show" }));
    const sheet = await screen.findByRole("dialog");
    expect(await within(sheet).findByText(/Waiting to be added to Sonarr/)).toBeTruthy();
    expect(within(sheet).queryByRole("button", { name: "Reject" })).toBeNull();
    fireEvent.click(within(sheet).getByRole("button", { name: "Cancel approval" }));
    await waitFor(() => expect(api.find("POST", "/discovery/actions")).toHaveLength(1));
    expect(api.find("POST", "/discovery/actions")[0]?.body).toEqual({
      action: "reject",
      ids: [4],
    });
  });

  it("looks a title up again after the lookup failed", async () => {
    let calls = 0;
    const api = conflictServer({
      "GET /discovery/candidates/{id}/tvdb-suggestions": () =>
        ++calls === 1
          ? {
              status: 429,
              body: apiError("too_many_requests", "Wait a second between lookups."),
            }
          : SUGGESTIONS,
    });
    renderApp("/upcoming");
    fireEvent.click(await screen.findByRole("button", { name: "Conflicted Show" }));
    const sheet = await screen.findByRole("dialog");
    const find = await within(sheet).findByRole("button", { name: "Find on TVDB by title" });
    fireEvent.click(find);
    expect(await within(sheet).findByText("Wait a second between lookups.")).toBeTruthy();
    fireEvent.click(find);
    expect(
      await within(sheet).findByRole("button", { name: "Conflicted Show (2027)" }),
    ).toBeTruthy();
    expect(api.find("GET", "/discovery/candidates/3/tvdb-suggestions")).toHaveLength(2);
  });
});

describe("discovery page", () => {
  it("says when the sources could not be loaded instead of dropping the card", async () => {
    server({
      "GET /discovery/status": { status: 500, body: apiError("internal", "Status failed.") },
    });
    renderApp("/discovery");
    expect(await screen.findByText("Could not load the sources")).toBeTruthy();
  });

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
    const newRule = await screen.findByRole("button", { name: "New rule" });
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

  it("creates a movie rule for Radarr with films only", async () => {
    const api = server({
      "GET /discovery/radarr/{id}/options": {
        status: 200,
        body: {
          root_folders: ["/movies/anime"],
          quality_profiles: [{ id: 6, name: "HD-1080p" }],
          tags: [],
        },
      },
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
    const newRule = await screen.findByRole("button", { name: "New rule" });
    await waitFor(() => expect((newRule as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(newRule);
    const dialog = await screen.findByRole("dialog", { name: "New discovery rule" });
    // The choice is short enough for its field; whose sequels it means stands under it.
    expect(within(dialog).getByRole("option", { name: "Only yours" })).toBeTruthy();
    expect(within(dialog).getByText(/^Yours: of shows in Sonarr, whatever/)).toBeTruthy();
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "Anime films" } });
    fireEvent.click(within(dialog).getByLabelText(/Anime films/));
    expect(within(dialog).getByText(/^Yours: of shows in Sonarr or movies in Radarr/)).toBeTruthy();
    // Radarr's own folders and settings; no show formats or season options.
    await within(dialog).findByRole("option", { name: "/movies/anime" });
    expect(within(dialog).getByRole("group", { name: "Radarr" })).toBeTruthy();
    expect(within(dialog).queryByRole("group", { name: "Formats" })).toBeNull();
    expect(within(dialog).queryByLabelText("Season folders")).toBeNull();
    fireEvent.change(within(dialog).getByLabelText("Minimum availability"), {
      target: { value: "inCinemas" },
    });
    fireEvent.click(within(dialog).getByLabelText(/Add it to Radarr automatically/));
    fireEvent.click(within(dialog).getByRole("button", { name: "Create rule" }));
    await waitFor(() => expect(api.find("POST", "/discovery/rules")).toHaveLength(1));
    const body = api.find("POST", "/discovery/rules")[0]?.body as { definition: RuleDef };
    const def = body.definition;
    expect(def.sonarr).toBeUndefined();
    expect(def.radarr).toEqual({
      instance_id: 1,
      root_folder: "/movies/anime",
      quality_profile_id: 6,
      tags: ["predatarr-discover"],
      minimum_availability: "inCinemas",
      search_on_add: false,
    });
    expect(def.match?.formats).toEqual(["MOVIE"]);
    expect(def.action).toBe("add");
    expect(api.find("GET", "/discovery/radarr/1/options").length).toBeGreaterThan(0);
  });

  it("sends a show rule's minimum episodes, and none for a movie rule", async () => {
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
    const newRule = await screen.findByRole("button", { name: "New rule" });
    await waitFor(() => expect((newRule as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(newRule);
    const dialog = await screen.findByRole("dialog", { name: "New discovery rule" });
    await within(dialog).findByRole("option", { name: "/tv/anime" });
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "Long shows" } });
    const episodes = within(dialog).getByLabelText("Minimum episodes");
    fireEvent.change(episodes, { target: { value: "0" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create rule" }));
    expect(await within(dialog).findByText(/1 to 10,000/)).toBeTruthy();
    expect(api.find("POST", "/discovery/rules")).toHaveLength(0);
    fireEvent.change(episodes, { target: { value: "13" } });
    fireEvent.click(within(dialog).getByLabelText(/Anime films/));
    expect(within(dialog).queryByLabelText("Minimum episodes")).toBeNull();
    fireEvent.click(within(dialog).getByLabelText(/Anime shows/));
    fireEvent.click(within(dialog).getByRole("button", { name: "Create rule" }));
    await waitFor(() => expect(api.find("POST", "/discovery/rules")).toHaveLength(1));
    const body = api.find("POST", "/discovery/rules")[0]?.body as { definition: RuleDef };
    expect(body.definition.match?.min_episodes).toBe(13);
  });

  it("sends the genres, tags and source material a rule asks for", async () => {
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
    const newRule = await screen.findByRole("button", { name: "New rule" });
    await waitFor(() => expect((newRule as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(newRule);
    const dialog = await screen.findByRole("dialog", { name: "New discovery rule" });
    await within(dialog).findByRole("option", { name: "/tv/anime" });
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "Picky" } });
    const tick = (group: string, name: string) =>
      fireEvent.click(
        within(within(dialog).getByRole("group", { name: group })).getByLabelText(name),
      );
    tick("Only these genres", "Romance");
    tick("Only this source material", "Light novel");
    tick("Exclude source material", "Video game");
    fireEvent.change(within(dialog).getByLabelText("Only with these tags"), {
      target: { value: "Isekai, Time Skip" },
    });
    const rank = within(dialog).getByLabelText("Lowest tag rank");
    fireEvent.change(rank, { target: { value: "101" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create rule" }));
    expect(await within(dialog).findByText(/0 to 100/)).toBeTruthy();
    expect(api.find("POST", "/discovery/rules")).toHaveLength(0);
    fireEvent.change(rank, { target: { value: "80" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create rule" }));
    await waitFor(() => expect(api.find("POST", "/discovery/rules")).toHaveLength(1));
    const body = api.find("POST", "/discovery/rules")[0]?.body as { definition: RuleDef };
    expect(body.definition.match?.genres?.include_any).toEqual(["Romance"]);
    expect(body.definition.match?.sources).toEqual({
      include_any: ["LIGHT_NOVEL"],
      exclude_any: ["VIDEO_GAME"],
    });
    expect(body.definition.match?.tags).toEqual({
      include_any: ["Isekai", "Time Skip"],
      exclude_any: [],
      min_rank: 80,
    });
  });

  it("saves the check's reach and its pace towards AniList", async () => {
    const api = server({ "PATCH /discovery/settings": { status: 200, body: SETTINGS } });
    renderApp("/discovery");
    const set = async (name: string, value: string, sent: object, n: number) => {
      const field = await screen.findByLabelText(name);
      fireEvent.change(field, { target: { value } });
      fireEvent.blur(field);
      await waitFor(() => expect(api.find("PATCH", "/discovery/settings")).toHaveLength(n));
      expect(api.find("PATCH", "/discovery/settings")[n - 1]?.body).toEqual(sent);
    };
    await set("Look back (days)", "30", { lookback_days: 30 }, 1);
    await set("AniList pages per check", "5", { max_pages: 5 }, 2);
    await set("AniList requests per minute", "10", { anilist_rpm: 10 }, 3);
    await set("Refresh the ID lists every (days)", "3", { mapping_list_refresh: 259_200 }, 4);
  });

  it("saves when mapping stops", async () => {
    const api = server({ "PATCH /discovery/settings": { status: 200, body: SETTINGS } });
    renderApp("/discovery");
    const days = await screen.findByLabelText("Stop trying to map a show after (days)");
    fireEvent.change(days, { target: { value: "90" } });
    fireEvent.blur(days);
    await waitFor(() => expect(api.find("PATCH", "/discovery/settings")).toHaveLength(1));
    expect(api.find("PATCH", "/discovery/settings")[0]?.body).toEqual({
      unmapped_give_up_days: 90,
    });
  });

  it("opens a new rule on its name and creates it on Enter there", async () => {
    const api = server({
      "POST /discovery/rules": (c: Call) => ({
        status: 201,
        body: { id: 1, ...(c.body as object), updated_at: 1 },
      }),
    });
    renderApp("/discovery");
    const newRule = await screen.findByRole("button", { name: "New rule" });
    await waitFor(() => expect((newRule as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(newRule);
    const dialog = await screen.findByRole("dialog", { name: "New discovery rule" });
    await within(dialog).findByRole("option", { name: "/tv/anime" });
    const name = within(dialog).getByLabelText<HTMLInputElement>("Name");
    expect(document.activeElement).toBe(name);
    fireEvent.change(name, { target: { value: "Seasonal TV" } });
    // Enter in a field submits its form, through the form's submit button.
    const save = within(dialog).getByRole<HTMLButtonElement>("button", { name: "Create rule" });
    expect(save.type).toBe("submit");
    expect(save.form).toBe(name.form);
    fireEvent.submit(name.form as HTMLFormElement);
    await waitFor(() => expect(api.find("POST", "/discovery/rules")).toHaveLength(1));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("takes focus to the first field in error when it refuses to save", async () => {
    const api = server();
    renderApp("/discovery");
    const newRule = await screen.findByRole("button", { name: "New rule" });
    await waitFor(() => expect((newRule as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(newRule);
    const dialog = await screen.findByRole("dialog", { name: "New discovery rule" });
    await within(dialog).findByRole("option", { name: "/tv/anime" });
    const create = within(dialog).getByRole("button", { name: "Create rule" });
    const press = (button: HTMLElement) => {
      button.focus();
      fireEvent.click(button);
    };
    press(create);
    await waitFor(() => expect(document.activeElement).toBe(within(dialog).getByLabelText("Name")));

    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "Seasonal" } });
    fireEvent.click(within(dialog).getByLabelText("TV"));
    fireEvent.click(within(dialog).getByLabelText("ONA"));
    press(within(dialog).getByRole("button", { name: "Preview" }));
    await waitFor(() => expect(document.activeElement).toBe(within(dialog).getByLabelText("TV")));
    expect(
      within(dialog).getByRole("group", {
        name: "Formats",
        description: "Pick at least one format.",
      }),
    ).toBeTruthy();
    press(create);
    await waitFor(() => expect(document.activeElement).toBe(within(dialog).getByLabelText("TV")));
    expect(api.find("POST", "/discovery/rules")).toHaveLength(0);
    expect(api.find("POST", "/discovery/rules/preview")).toHaveLength(0);
  });

  it("marks a preview the rule has changed since", async () => {
    const api = server({
      "POST /discovery/rules/preview": {
        status: 200,
        body: {
          candidates: 1_300,
          counts: [{ key: "match", count: 40 }],
          samples: [],
          library_known: true,
        },
      },
    });
    renderApp("/discovery");
    const newRule = await screen.findByRole("button", { name: "New rule" });
    await waitFor(() => expect((newRule as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(newRule);
    const dialog = await screen.findByRole("dialog", { name: "New discovery rule" });
    await within(dialog).findByRole("option", { name: "/tv/anime" });
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "Seasonal" } });
    const preview = within(dialog).getByRole("button", { name: "Preview" });
    fireEvent.click(preview);
    expect(await within(dialog).findByText("40 of 1,300 known shows match.")).toBeTruthy();
    // The name does not change what matches.
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "Seasonal TV" } });
    expect(within(dialog).queryByText(/Changed since this preview/)).toBeNull();
    fireEvent.change(within(dialog).getByLabelText("Minimum popularity"), {
      target: { value: "20000" },
    });
    expect(within(dialog).getByText(/Changed since this preview/)).toBeTruthy();
    fireEvent.click(preview);
    await waitFor(() => expect(api.find("POST", "/discovery/rules/preview")).toHaveLength(2));
    await waitFor(() =>
      expect(within(dialog).queryByText(/Changed since this preview/)).toBeNull(),
    );
  });

  it("asks before discarding an edited rule", async () => {
    server();
    renderApp("/discovery");
    const newRule = await screen.findByRole("button", { name: "New rule" });
    await waitFor(() => expect((newRule as HTMLButtonElement).disabled).toBe(false));
    const open = async () => {
      fireEvent.click(newRule);
      const dialog = await screen.findByRole("dialog", { name: "New discovery rule" });
      // Sonarr's folders and profiles fill in defaults; that is not an edit.
      await within(dialog).findByRole("option", { name: "/tv/anime" });
      return dialog;
    };
    // Untouched, a click beside it closes it without a question.
    pressBackdrop(await open());
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

    const dialog = await open();
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "Seasonal" } });
    pressBackdrop(dialog);
    expect(screen.getByRole("dialog")).toBe(dialog);
    expect(screen.queryByRole("alertdialog")).toBeNull();
    pressEscape(dialog);
    answerDiscard("Keep editing");
    expect(screen.getByRole("dialog")).toBe(dialog);
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    answerDiscard("Discard");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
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
    const newRule = await screen.findByRole("button", { name: "New rule" });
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
    expect(within(dialog).getByText("A whole number from 0 to 10,000,000.")).toBeTruthy();
    expect(api.find("POST", "/discovery/rules/preview")).toHaveLength(0);
    fireEvent.click(within(dialog).getByRole("button", { name: "Create rule" }));
    expect(within(dialog).getByText("A whole number from 0 to 1,000.")).toBeTruthy();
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
    const newRule = await screen.findByRole("button", { name: "New rule" });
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

  it("leaves the Sonarr options alone when discovery changes", async () => {
    installEventSource();
    const api = server();
    renderApp("/discovery");
    const newRule = await screen.findByRole("button", { name: "New rule" });
    await waitFor(() => expect((newRule as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(newRule);
    const dialog = await screen.findByRole("dialog", { name: "New discovery rule" });
    await within(dialog).findByRole("option", { name: "/tv/anime" });
    const options = () => api.find("GET", "/discovery/sonarr/2/options");
    expect(options()).toHaveLength(1);
    const rules = api.find("GET", "/discovery/rules").length;
    act(() => MockEventSource.latest().emit("discovery.updated", { phase: "decisions" }));
    await waitFor(() => expect(api.find("GET", "/discovery/rules").length).toBeGreaterThan(rules));
    await settle();
    expect(options()).toHaveLength(1);
  });

  it("marks a rule's Delete as destructive", async () => {
    const rule = {
      id: 7,
      position: 0,
      definition: {
        name: "Seasonal",
        sonarr: { instance_id: 2, root_folder: "/tv/anime", quality_profile_id: 4 },
      },
      updated_at: 1,
    };
    server({ "GET /discovery/rules": { status: 200, body: [rule] } });
    renderApp("/discovery");
    const del = await screen.findByRole("button", { name: "Delete Seasonal" });
    expect(del.className).toMatch(/danger/);
    // Each row's buttons name their rule, as on the indexer list.
    expect(screen.getByRole("button", { name: "Edit Seasonal" })).toBeTruthy();
  });

  it("offers a retry when the settings fail to load", async () => {
    let fail = true;
    server({
      "GET /discovery/settings": () =>
        fail
          ? { status: 500, body: apiError("internal", "Try again.") }
          : { status: 200, body: SETTINGS },
    });
    renderApp("/discovery");
    expect(await screen.findByText("Try again.")).toBeTruthy();
    fail = false;
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByLabelText("Check the sources automatically")).toBeTruthy();
  });

  // jsdom lays nothing out, and a CSS module hands out a class name for any key.
  it("spaces the settings card evenly, with no gap for its empty status line", async () => {
    server();
    renderApp("/discovery");
    const title = await screen.findByRole("heading", { name: "Settings" });
    const card = title.closest("section") as HTMLElement;
    expect(card.classList.contains(discovery.settings as string)).toBe(true);
    // The stack's gap spaces the title, not its margin as well.
    expect(title.classList.contains(ui.flush as string)).toBe(true);
    const status = within(card).getByRole("status");
    expect(status.textContent).toBe("");
    expect(status.classList.contains(discovery.note as string)).toBe(true);
    // Relative to web/, where vitest runs.
    const css = fs.readFileSync("src/pages/discovery/Discovery.module.css", "utf8");
    expect(css).toMatch(/\.settings \{[^}]*display: grid;[^}]*gap: var\(--sp-3\);/);
    expect(css).toMatch(/\.note:empty \{[^}]*position: absolute;/);
  });

  it("scrolls the sources table on its own", async () => {
    server();
    renderApp("/discovery");
    const table = await screen.findByRole("table");
    expect(table.parentElement?.className).toMatch(/tableWrap/);
  });

  it("turns automatic checks on with a partial PATCH", async () => {
    const api = server({
      "PATCH /discovery/settings": (c: Call) => ({
        status: 200,
        body: { ...SETTINGS, ...(c.body as object) },
      }),
    });
    renderApp("/discovery");
    fireEvent.click(await screen.findByLabelText("Check the sources automatically"));
    await waitFor(() => expect(api.find("PATCH", "/discovery/settings")).toHaveLength(1));
    expect(api.find("PATCH", "/discovery/settings")[0]?.body).toEqual({ discovery_enabled: true });
    expect(await screen.findByText("Saved.")).toBeTruthy();
  });

  it("saves a number on Enter and says it saved", async () => {
    const api = server({
      "PATCH /discovery/settings": (c: Call) => ({
        status: 200,
        body: { ...SETTINGS, ...(c.body as object) },
      }),
    });
    let release = () => {};
    const held = new Promise<void>((r) => (release = r));
    let patches = 0;
    vi.stubGlobal("fetch", async (r: Request) => {
      if (r.method === "PATCH") {
        patches += 1;
        await held;
      }
      return api.fetch(r);
    });
    renderApp("/discovery");
    const input = (await screen.findByLabelText("Broadcast seasons ahead")) as HTMLInputElement;
    fireEvent.change(input, { target: { value: "2" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(patches).toBe(1));
    // Leaving the field before the answer is in, or Enter again, sends it no second time.
    fireEvent.blur(input);
    fireEvent.keyDown(input, { key: "Enter" });
    await settle();
    expect(patches).toBe(1);
    release();
    await waitFor(() => expect(api.find("PATCH", "/discovery/settings")).toHaveLength(1));
    expect(api.find("PATCH", "/discovery/settings")[0]?.body).toEqual({ seasons_ahead: 2 });
    expect(await screen.findByText("Saved.")).toBeTruthy();
    // Nor does leaving it afterwards.
    fireEvent.blur(input);
    await settle();
    expect(patches).toBe(1);
  });

  it("stops saying it saved once a number is edited again", async () => {
    server({
      "PATCH /discovery/settings": (c: Call) => ({
        status: 200,
        body: { ...SETTINGS, ...(c.body as object) },
      }),
    });
    renderApp("/discovery");
    const seasons = await screen.findByLabelText("Broadcast seasons ahead");
    fireEvent.change(seasons, { target: { value: "2" } });
    fireEvent.blur(seasons);
    expect(await screen.findByText("Saved.")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Automatic adds per check"), {
      target: { value: "900" },
    });
    expect(screen.getByText("A whole number from 0 to 100.")).toBeTruthy();
    expect(screen.queryByText("Saved.")).toBeNull();
  });

  it("puts a number back when saving it fails", async () => {
    server({
      "PATCH /discovery/settings": { status: 500, body: apiError("internal", "Try again.") },
    });
    renderApp("/discovery");
    const input = (await screen.findByLabelText("Broadcast seasons ahead")) as HTMLInputElement;
    fireEvent.change(input, { target: { value: "3" } });
    fireEvent.blur(input);
    expect(await screen.findByText("Try again.")).toBeTruthy();
    expect(input.value).toBe("1");
  });
});

describe("catalogs", () => {
  const RADARR = instance({ id: 3, kind: "radarr", name: "Radarr" });
  const routes = () => ({
    "GET /instances": { status: 200, body: [SONARR, RADARR] },
    "GET /discovery/settings": { status: 200, body: {} },
    "GET /discovery/status": { status: 404, body: {} },
    "GET /discovery/sonarr/{id}/options": {
      status: 200,
      body: { root_folders: ["/tv"], quality_profiles: [{ id: 1, name: "HD" }], tags: [] },
    },
    "GET /discovery/radarr/{id}/options": {
      status: 200,
      body: { root_folders: ["/movies"], quality_profiles: [{ id: 1, name: "HD" }], tags: [] },
    },
  });

  async function openNewRule() {
    const [add] = await screen.findAllByRole<HTMLButtonElement>("button", { name: /New rule/ });
    await waitFor(() => expect(add?.disabled).toBe(false));
    fireEvent.click(add as HTMLElement);
  }

  it("starts a series rule from its own defaults and sends what fits it", async () => {
    const api = mockApi({
      ...routes(),
      "GET /discovery/rules": { status: 200, body: [] },
      "POST /discovery/rules": { status: 201, body: {} },
    });
    renderPage(<DiscoveryPage />);
    await openNewRule();
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByRole("group", { name: "Formats" })).toBeTruthy();
    expect(within(dialog).getByLabelText<HTMLInputElement>("Countries").value).toBe("JP");

    fireEvent.click(within(dialog).getByLabelText(/^Series/));
    expect(within(dialog).queryByRole("group", { name: "Formats" })).toBeNull();
    expect(within(dialog).queryByLabelText("Exclude tags")).toBeNull();
    expect(within(dialog).getByLabelText<HTMLInputElement>("Countries").value).toBe("");
    expect(within(dialog).getByRole("group", { name: "Only this show type" })).toBeTruthy();

    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "Dramas" } });
    fireEvent.change(within(dialog).getByLabelText("Languages"), {
      target: { value: "English, German" },
    });
    const genres = within(dialog).getByRole("group", { name: "Only these genres" });
    fireEvent.click(within(genres).getByLabelText("Science-Fiction"));
    fireEvent.click(within(dialog).getByRole("button", { name: "Create rule" }));
    await waitFor(() => expect(api.find("POST", "/discovery/rules")).toHaveLength(1));
    const sent = api.find("POST", "/discovery/rules")[0]?.body as {
      definition: { catalog: string; match: Record<string, unknown>; radarr?: unknown };
    };
    expect(sent.definition.catalog).toBe("series");
    expect(sent.definition.radarr).toBeUndefined();
    expect(sent.definition.match).toMatchObject({
      formats: ["TV"],
      countries: [],
      languages: ["English", "German"],
      genres: { include_any: ["Science-Fiction"], exclude_any: [] },
    });
  });

  it("offers no anime vocabulary to a movies rule", async () => {
    mockApi({ ...routes(), "GET /discovery/rules": { status: 200, body: [] } });
    renderPage(<DiscoveryPage />);
    await openNewRule();
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByLabelText(/^Movies/));
    const genres = within(dialog).getByRole("group", { name: "Only these genres" });
    expect(within(genres).getByLabelText("Science Fiction")).toBeTruthy();
    expect(within(genres).queryByLabelText("Mecha")).toBeNull();
    expect(within(dialog).queryByLabelText("Sequels")).toBeNull();
    expect(within(dialog).queryByRole("group", { name: /show type|source material/ })).toBeNull();
  });

  it("groups the rules by catalog", async () => {
    const rule = (id: number, name: string, catalog: string) => ({
      id,
      position: id,
      updated_at: 1,
      definition: {
        name,
        catalog,
        match: { formats: ["TV"], countries: [], min_popularity: 0 },
        sonarr: { instance_id: 2, root_folder: "/tv", quality_profile_id: 1 },
      },
    });
    mockApi({
      ...routes(),
      "GET /discovery/rules": {
        status: 200,
        body: [rule(1, "Dramas", "series"), rule(2, "Seasonal", "anime")],
      },
    });
    renderPage(<DiscoveryPage />);
    const series = await screen.findByRole("region", { name: "Series rules" });
    expect(within(series).getByRole("button", { name: "Dramas" })).toBeTruthy();
    expect(within(series).queryByRole("button", { name: "Seasonal" })).toBeNull();
    expect(screen.getByRole("region", { name: "Anime rules" })).toBeTruthy();
    expect(screen.queryByRole("region", { name: "Movies rules" })).toBeNull();
  });

  it("asks the server for one catalog on Upcoming", async () => {
    const api = mockApi({
      ...routes(),
      "GET /discovery/candidates": { status: 200, body: { items: [], next_cursor: null } },
    });
    renderPage(<UpcomingPage />);
    const pick = await screen.findByRole<HTMLSelectElement>("combobox", { name: "Catalog" });
    fireEvent.change(pick, { target: { value: "series" } });
    await waitFor(() =>
      expect(api.find("GET", "/discovery/candidates").at(-1)?.url.searchParams.get("catalog")).toBe(
        "series",
      ),
    );
    expect(pick.value).toBe("series");
  });
});
