import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useNavigate } from "react-router";
import { describe, expect, it, vi } from "vitest";
import { answerDiscard } from "../../test/discard";
import { instance, SETTINGS } from "../../test/fixtures";
import { apiError, mockApi } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { useRenames, useTitle, useTitles, useTitleSources } from "./queries";
import { TitlesPage } from "./TitlesPage";

/** The browser's Back button. */
function BackButton() {
  const navigate = useNavigate();
  return <button onClick={() => void navigate(-1)}>Browser back</button>;
}

/** WCAG 2.5.3 Label in Name: a button's accessible name contains the text it shows. */
function expectLabelsInNames(root: HTMLElement) {
  const buttons = within(root).getAllByRole("button");
  expect(buttons.length).toBeGreaterThan(0);
  for (const b of buttons) {
    const name = b.getAttribute("aria-label");
    if (!name) continue;
    const copy = b.cloneNode(true) as HTMLElement;
    copy.querySelectorAll('[aria-hidden="true"]').forEach((n) => n.remove());
    const shown = (copy.textContent ?? "").replace(/\s+/g, " ").trim();
    if (/\p{L}/u.test(shown)) expect(name).toContain(shown);
  }
}

const value = (el: HTMLElement) => (el as HTMLInputElement | HTMLSelectElement).value;

const on = instance({ settings: { ...SETTINGS, titles_enabled: true } });
const off = instance({ id: 2, name: "Sonarr", kind: "sonarr" });

const item = (over = {}) => ({
  id: 1,
  instance_id: 1,
  kind: "movie",
  title: "The Godfather",
  year: 1972,
  tvdb_id: null,
  tmdb_id: 238,
  imdb_id: 68646,
  alias_count: 1,
  best_title: "Der Pate",
  status: "resolved",
  ...over,
});

const alias = (over = {}) => ({
  id: 10,
  title: "Der Pate",
  source: "imdb",
  role: "official",
  region: "DE",
  blocked: false,
  ...over,
});

const sources = (over = {}) => ({
  items: 2,
  resolved: 1,
  indexed: 2,
  sources: [
    {
      source: "imdb",
      status: "ok",
      last_pass_at: 100,
      last_ok_at: 100,
      last_error: null,
      rows_kept: 5,
      running: false,
    },
    {
      source: "wikidata",
      status: "never",
      last_pass_at: null,
      last_ok_at: null,
      last_error: null,
      rows_kept: 0,
      running: false,
    },
  ],
  ...over,
});

const yieldBody = (over: Record<string, unknown> = {}) => ({
  days: 30,
  settings: { trim: false, min_queries: 300, min_grabs: 1, window_days: 30, off_sources: [] },
  rows: [],
  ...over,
});

const base = (extra: Parameters<typeof mockApi>[0] = {}) => ({
  "GET /instances": { status: 200, body: [on, off] },
  "GET /titles/sources": { status: 200, body: sources() },
  "GET /titles/renames": { status: 200, body: [] },
  "GET /titles/stats": { status: 200, body: [] },
  "GET /titles/yield": { status: 200, body: yieldBody() },
  "GET /titles": {
    status: 200,
    body: {
      total: 2,
      items: [
        item(),
        item({ id: 2, title: "The Matrix", alias_count: 0, best_title: null, status: "gap" }),
      ],
    },
  },
  ...extra,
});

describe("language titles page", () => {
  it("asks for titles that share a name, and says what to do about them", async () => {
    const api = mockApi(base());
    renderPage(<TitlesPage />);
    const items = await screen.findByRole("region", { name: "Library titles" });
    expect(within(items).queryByText(/share a title with another item/)).toBeNull();
    fireEvent.change(within(items).getByLabelText("Show"), { target: { value: "ambiguous" } });
    expect(await within(items).findByText(/share a title with another item/)).toBeTruthy();
    await waitFor(() =>
      expect(api.find("GET", "/titles").at(-1)?.url.searchParams.get("status")).toBe("ambiguous"),
    );
  });

  it("adds up the activity per instance over the chosen period", async () => {
    const day = (d: number, instance_id: number, renamed: number) => ({
      day: d,
      instance_id,
      expanded: 2,
      extra_queries: 3,
      renamed,
      would_rename: 1,
      ambiguous: 4,
    });
    const api = mockApi(
      base({ "GET /titles/stats": { status: 200, body: [day(1, 1, 5), day(2, 1, 6)] } }),
    );
    renderPage(<TitlesPage />);
    const card = await screen.findByRole("region", { name: "Title activity" });
    const row = await within(card).findByRole("row", { name: /Radarr/ });
    expect(
      within(row)
        .getAllByRole("cell")
        .map((c) => c.textContent),
    ).toEqual(expect.arrayContaining(["4", "6", "11", "2", "8"]));
    fireEvent.click(within(card).getByRole("button", { name: "7 days" }));
    await waitFor(() =>
      expect(api.find("GET", "/titles/stats").at(-1)?.url.searchParams.get("days")).toBe("7"),
    );
  });

  it("shows what the extra searches brought and saves the switches", async () => {
    const row = (source: string, over: Record<string, unknown> = {}) => ({
      instance_id: 1,
      instance: "Radarr",
      indexer_id: 3,
      indexer: "NZBs",
      source,
      queries: 400,
      fresh: 12,
      sent: 9,
      grabs: 0,
      stopped: false,
      ...over,
    });
    let settings: unknown = yieldBody().settings;
    const api = mockApi(
      base({
        "GET /titles/yield": () => ({
          status: 200,
          body: yieldBody({
            settings,
            rows: [row("imdb", { stopped: true }), row("library", { grabs: 2 })],
          }),
        }),
        "PUT /titles/yield/settings": (c) => {
          settings = c.body;
          return { status: 200, body: c.body };
        },
      }),
    );
    renderPage(<TitlesPage />);
    const card = await screen.findByRole("region", { name: "What the extra searches bring" });
    const imdb = await within(card).findByRole("row", { name: /IMDb dataset/ });
    expect(within(imdb).getByText("Stopped")).toBeTruthy();
    expect(within(imdb).getByText("400")).toBeTruthy();
    const own = within(card).getByRole("row", { name: /own title/ });
    expect(within(own).getByText("Running")).toBeTruthy();

    fireEvent.click(within(card).getByRole("checkbox", { name: "Wikidata" }));
    fireEvent.click(
      within(card).getByRole("checkbox", { name: /Stop the searches of a title source/ }),
    );
    fireEvent.change(within(card).getByLabelText(/Searches before stopping/), {
      target: { value: "10" },
    });
    expect(
      (within(card).getByRole("button", { name: "Save switches" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    fireEvent.change(within(card).getByLabelText(/Searches before stopping/), {
      target: { value: "500" },
    });
    const saveButton = within(card).getByRole("button", { name: "Save switches" });
    saveButton.focus();
    fireEvent.click(saveButton);
    await waitFor(() => expect(api.find("PUT", "/titles/yield/settings")).toHaveLength(1));
    expect(api.find("PUT", "/titles/yield/settings")[0]?.body).toEqual({
      trim: true,
      min_queries: 500,
      min_grabs: 1,
      window_days: 30,
      off_sources: ["wikidata"],
    });
    // The refetch with the new settings neither hides the note nor drops the focus.
    await waitFor(() => expect(api.find("GET", "/titles/yield")).toHaveLength(2));
    expect(await within(card).findByText("Saved.")).toBeTruthy();
    await new Promise((r) => setTimeout(r, 50));
    expect(within(card).getByText("Saved.")).toBeTruthy();
    expect(document.activeElement).toBe(saveButton);
    expect(
      (within(card).getByLabelText(/Searches before stopping/) as HTMLInputElement).value,
    ).toBe("500");
  });

  it("says when a period holds no activity", async () => {
    mockApi(base({ "GET /titles/stats": { status: 200, body: [] } }));
    renderPage(<TitlesPage />);
    const card = await screen.findByRole("region", { name: "Title activity" });
    expect(await within(card).findByText("Nothing in this period")).toBeTruthy();
  });

  it("shows the sources, the coverage and what is resolved", async () => {
    mockApi(base());
    renderPage(<TitlesPage />);
    const src = await screen.findByRole("list", { name: "Sources" });
    expect(within(src).getByText("IMDb dataset")).toBeTruthy();
    expect(within(src).getByText("Up to date")).toBeTruthy();
    expect(within(src).getByText("Not run yet")).toBeTruthy();
    // A relative time also gives the exact one.
    expect(
      within(src)
        .getByText(/Last updated/)
        .querySelector("time")?.dateTime,
    ).toBe(new Date(100_000).toISOString());
    const items = await screen.findByRole("list", { name: "Items" });
    expect(within(items).getByText("The Godfather (1972)")).toBeTruthy();
    expect(within(items).getByText("Der Pate")).toBeTruthy();
    expect(within(items).getByText("1 language title")).toBeTruthy();
    expect(within(items).getByText("No language title")).toBeTruthy();
  });

  it("groups the digits of large counts", async () => {
    mockApi(
      base({
        "GET /titles/sources": {
          status: 200,
          body: sources({
            sources: [{ ...sources().sources[0], rows_kept: 48_211 }],
          }),
        },
        "GET /titles": {
          status: 200,
          body: { total: 1_234, items: [item()] },
        },
      }),
    );
    renderPage(<TitlesPage />);
    const src = await screen.findByRole("list", { name: "Sources" });
    expect(within(src).getByText("48,211 titles")).toBeTruthy();
    expect(await screen.findByRole("button", { name: "Load more (1 of 1,234)" })).toBeTruthy();
  });

  it("explains a failed source in words and keeps the old titles in view", async () => {
    mockApi(
      base({
        "GET /titles/sources": {
          status: 200,
          body: sources({
            sources: [
              {
                source: "imdb",
                status: "error",
                last_pass_at: 100,
                last_ok_at: 50,
                last_error: "http_503",
                rows_kept: 5,
                running: false,
              },
              {
                source: "wikidata",
                status: "error",
                last_pass_at: 100,
                last_ok_at: null,
                last_error: "http_429",
                rows_kept: 0,
                running: false,
              },
            ],
          }),
        },
      }),
    );
    renderPage(<TitlesPage />);
    expect(
      await screen.findByText(/The host answered 503\. The titles from before are kept\./),
    ).toBeTruthy();
    expect(screen.getByText(/The service asked for fewer requests/)).toBeTruthy();
  });

  it("names every button after the label it shows", async () => {
    mockApi(base());
    renderPage(<TitlesPage />);
    await screen.findByRole("list", { name: "Sources" });
    await screen.findByRole("list", { name: "Items" });
    expectLabelsInNames(document.body);
  });

  it("updates a source on request", async () => {
    const api = mockApi(base({ "POST /titles/refresh": { status: 202 } }));
    renderPage(<TitlesPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Update now: IMDb dataset" }));
    await waitFor(() => expect(api.find("POST", "/titles/refresh")).toHaveLength(1));
    expect(api.find("POST", "/titles/refresh")[0]?.body).toEqual({ source: "imdb" });
  });

  it("marks only the source being updated as busy", async () => {
    let release = () => {};
    const held = new Promise<void>((r) => (release = r));
    const api = mockApi(base({ "POST /titles/refresh": { status: 202 } }));
    vi.stubGlobal("fetch", async (r: Request) => {
      if (new URL(r.url).pathname.endsWith("/titles/refresh")) await held;
      return api.fetch(r);
    });
    renderPage(<TitlesPage />);
    const imdb = await screen.findByRole("button", { name: "Update now: IMDb dataset" });
    fireEvent.click(imdb);
    await waitFor(() => expect(imdb.getAttribute("aria-busy")).toBe("true"));
    const src = screen.getByRole("list", { name: "Sources" });
    const others = within(src)
      .getAllByRole("button", { name: /^Update now/ })
      .filter((b) => b !== imdb);
    expect(others.length).toBeGreaterThan(0);
    for (const b of others) {
      expect(b.getAttribute("aria-busy")).toBeNull();
      expect((b as HTMLButtonElement).disabled).toBe(false);
    }
    release();
    await waitFor(() => expect(imdb.getAttribute("aria-busy")).toBeNull());
  });

  it("refreshes the list when a source pass finishes", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let running = true;
    const api = mockApi(
      base({
        "GET /titles/sources": () => ({
          status: 200,
          body: sources({
            sources: sources().sources.map((s) => (s.source === "imdb" ? { ...s, running } : s)),
          }),
        }),
      }),
    );
    renderPage(<TitlesPage />);
    const src = await screen.findByRole("list", { name: "Sources" });
    expect(within(src).getByText("Running")).toBeTruthy();
    await screen.findByRole("list", { name: "Items" });
    expect(api.find("GET", "/titles")).toHaveLength(1);

    // Still running: the list stays as it is.
    await act(() => vi.advanceTimersByTimeAsync(2_100));
    expect(api.find("GET", "/titles")).toHaveLength(1);

    running = false;
    await act(() => vi.advanceTimersByTimeAsync(2_100));
    await within(src).findByText("Up to date");
    await waitFor(() => expect(api.find("GET", "/titles")).toHaveLength(2));
    expect(api.find("GET", "/titles/renames")).toHaveLength(1);
  });

  it("says how many titles match, and that a new filter is loading", async () => {
    let release = () => {};
    const held = new Promise<void>((r) => (release = r));
    const api = mockApi(
      base({
        "GET /titles": (call) =>
          call.url.searchParams.get("status") === "gap"
            ? { status: 200, body: { total: 1, items: [item({ id: 2, status: "gap" })] } }
            : { status: 200, body: { total: 120, items: [item(), item({ id: 2 })] } },
      }),
    );
    // A "Without one" answer waits until the test lets it through.
    vi.stubGlobal("fetch", async (r: Request) => {
      if (new URL(r.url).searchParams.get("status") === "gap") await held;
      return api.fetch(r);
    });
    renderPage(<TitlesPage />);
    const region = await screen.findByRole("region", { name: "Library titles" });
    const status = await within(region).findByText("120 titles match · 2 shown");
    expect(status.getAttribute("role")).toBe("status");

    fireEvent.change(within(region).getByLabelText("Show"), { target: { value: "gap" } });
    await waitFor(() => expect(status.textContent).toBe("Searching…"));
    const items = within(region).getByRole("list", { name: "Items" });
    expect(items.getAttribute("aria-busy")).toBe("true");

    release();
    await waitFor(() => expect(status.textContent).toBe("1 title matches"));
    expect(items.getAttribute("aria-busy")).toBeNull();
  });

  it("filters the list by instance, status and text", async () => {
    const api = mockApi(base());
    renderPage(<TitlesPage />);
    await screen.findByRole("list", { name: "Items" });
    const items = screen.getByRole("region", { name: "Library titles" });
    fireEvent.change(within(items).getByLabelText("Show"), { target: { value: "gap" } });
    fireEvent.change(within(items).getByLabelText("Search titles"), { target: { value: "pate" } });
    fireEvent.change(within(items).getByLabelText("Instance"), { target: { value: "1" } });
    await waitFor(() => {
      const last = api.find("GET", "/titles").at(-1)?.url.searchParams;
      expect(last?.get("status")).toBe("gap");
      expect(last?.get("q")).toBe("pate");
      expect(last?.get("instance_id")).toBe("1");
    });
  });

  it("keeps the filters in the URL; typing replaces the entry, Back restores the last one", async () => {
    const api = mockApi(base());
    renderPage(
      <>
        <BackButton />
        <TitlesPage />
      </>,
      { path: "/titles", route: "/titles", before: ["/indexers"] },
    );
    await screen.findByRole("list", { name: "Items" });
    const items = screen.getByRole("region", { name: "Library titles" });
    fireEvent.change(within(items).getByLabelText("Show"), { target: { value: "gap" } });
    await waitFor(() => expect(currentLocation()).toBe("/titles?status=gap"));
    fireEvent.change(within(items).getByLabelText("Instance"), { target: { value: "1" } });
    await waitFor(() => expect(currentLocation()).toBe("/titles?status=gap&instance=1"));
    fireEvent.change(within(items).getByLabelText("Search titles"), { target: { value: "pa" } });
    fireEvent.change(within(items).getByLabelText("Search titles"), { target: { value: "pate " } });
    // The URL keeps the search as typed, like the other list pages; the API gets it trimmed.
    await waitFor(() => expect(currentLocation()).toBe("/titles?status=gap&instance=1&q=pate+"));
    await waitFor(() =>
      expect(api.find("GET", "/titles").at(-1)?.url.searchParams.get("q")).toBe("pate"),
    );

    // The search replaced the instance entry, so one Back undoes both.
    fireEvent.click(screen.getByRole("button", { name: "Browser back" }));
    await waitFor(() => expect(currentLocation()).toBe("/titles?status=gap"));
    expect(value(within(items).getByLabelText("Search titles"))).toBe("");
    expect(value(within(items).getByLabelText("Instance"))).toBe("");
    expect(value(within(items).getByLabelText("Show"))).toBe("gap");
    await waitFor(() => {
      const last = api.find("GET", "/titles").at(-1)?.url.searchParams;
      expect(last?.get("status")).toBe("gap");
      expect(last?.has("q")).toBe(false);
      expect(last?.has("instance_id")).toBe(false);
    });
    fireEvent.click(screen.getByRole("button", { name: "Browser back" }));
    await waitFor(() => expect(currentLocation()).toBe("/titles"));
    fireEvent.click(screen.getByRole("button", { name: "Browser back" }));
    await waitFor(() => expect(currentLocation()).toBe("/indexers"));
  });

  it("clears every filter from an empty result", async () => {
    const api = mockApi(
      base({
        "GET /titles": (call) =>
          call.url.searchParams.has("q")
            ? { status: 200, body: { total: 0, items: [] } }
            : { status: 200, body: { total: 1, items: [item()] } },
      }),
    );
    renderPage(<TitlesPage />, { path: "/titles?status=gap&instance=1&q=nix", route: "/titles" });
    const region = await screen.findByRole("region", { name: "Library titles" });
    expect(await within(region).findByText("Nothing matches")).toBeTruthy();
    fireEvent.click(within(region).getByRole("button", { name: "Clear filters" }));
    await waitFor(() => expect(currentLocation()).toBe("/titles"));
    expect(await within(region).findByText("The Godfather (1972)")).toBeTruthy();
    expect(value(within(region).getByLabelText("Search titles"))).toBe("");
    expect(value(within(region).getByLabelText("Show"))).toBe("");
    const last = api.find("GET", "/titles").at(-1)?.url.searchParams;
    expect([...(last?.keys() ?? [])]).toEqual(["limit"]);
  });

  it("labels the search box and hints at what it searches", async () => {
    mockApi(base());
    renderPage(<TitlesPage />);
    const items = await screen.findByRole("region", { name: "Library titles" });
    expect(within(items).getByRole("option", { name: "All instances" })).toBeTruthy();
    const box = within(items).getByRole("searchbox", { name: "Search titles" });
    expect(box.getAttribute("placeholder")).toBe("Search titles…");
  });

  it("reads the filters from the URL on load and drops the ones it does not know", async () => {
    const api = mockApi(base());
    const { unmount } = renderPage(<TitlesPage />, {
      path: "/titles?instance=1&status=gap&q=pate",
      route: "/titles",
    });
    const items = await screen.findByRole("region", { name: "Library titles" });
    await within(within(items).getByLabelText("Instance")).findByRole("option", { name: "Radarr" });
    expect(value(within(items).getByLabelText("Instance"))).toBe("1");
    expect(value(within(items).getByLabelText("Show"))).toBe("gap");
    expect(value(within(items).getByLabelText("Search titles"))).toBe("pate");
    await waitFor(() => expect(api.find("GET", "/titles")).toHaveLength(1));
    const first = api.find("GET", "/titles")[0]?.url.searchParams;
    expect(first?.get("instance_id")).toBe("1");
    expect(first?.get("status")).toBe("gap");
    expect(first?.get("q")).toBe("pate");
    unmount();

    const again = mockApi(base());
    renderPage(<TitlesPage />, { path: "/titles?instance=-3&status=all", route: "/titles" });
    await screen.findByRole("list", { name: "Items" });
    const query = again.find("GET", "/titles")[0]?.url.searchParams;
    expect(query?.has("instance_id")).toBe(false);
    expect(query?.has("status")).toBe(false);
  });

  it("pages through a long list by offset, past the server's 200 limit", async () => {
    const total = 230;
    const api = mockApi(
      base({
        "GET /titles": (call) => {
          const limit = Number(call.url.searchParams.get("limit") ?? 50);
          const offset = Number(call.url.searchParams.get("offset") ?? 0);
          // The server's bounds (src/http/routes/titles.rs).
          if (!(limit >= 1 && limit <= 200)) return { status: 400, body: apiError("invalid") };
          const ids = Array.from(
            { length: Math.max(0, Math.min(limit, total - offset)) },
            (_, i) => offset + i + 1,
          );
          return {
            status: 200,
            body: { total, items: ids.map((id) => item({ id, title: `Movie ${id}`, year: null })) },
          };
        },
      }),
    );
    renderPage(<TitlesPage />);
    // Text queries: role queries over a few hundred rows are slow enough to time out.
    for (const shown of [50, 100, 150, 200]) {
      fireEvent.click(await screen.findByText(`Load more (${shown} of ${total})`));
    }
    expect(await screen.findByText(`Movie ${total}`)).toBeTruthy();
    // The pages already loaded stay, the next one is appended.
    const items = screen.getByText("Movie 1").closest("ul");
    expect(items?.getAttribute("aria-label")).toBe("Items");
    expect(items?.children).toHaveLength(total);
    expect(screen.queryByText(/Load more/)).toBeNull();
    const calls = api.find("GET", "/titles").map((c) => c.url.searchParams);
    expect(calls.map((p) => p.get("offset"))).toEqual([null, "50", "100", "150", "200"]);
    expect(calls.every((p) => p.get("limit") === "50")).toBe(true);
  });

  it("shows a failed Load more at the button and keeps the loaded rows", async () => {
    let fail = true;
    mockApi(
      base({
        "GET /titles": (call) => {
          const offset = Number(call.url.searchParams.get("offset") ?? 0);
          if (offset > 0 && fail) {
            return { status: 503, body: apiError("unavailable", "Try again later.", "req-7") };
          }
          return {
            status: 200,
            body: {
              total: 3,
              items: offset > 0 ? [item({ id: 3, title: "Heat" })] : [item(), item({ id: 2 })],
            },
          };
        },
      }),
    );
    renderPage(<TitlesPage />);
    const region = await screen.findByRole("region", { name: "Library titles" });
    const more = await within(region).findByRole("button", { name: "Load more (2 of 3)" });
    fireEvent.click(more);
    const error = await within(region).findByText("Try again later.");
    // Next to the button, not above the list, and the list stays.
    expect(more.compareDocumentPosition(error) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(within(region).getByText("Request ID: req-7")).toBeTruthy();
    expect(within(region).queryByText("Could not load the titles")).toBeNull();
    expect(within(region).getAllByRole("button", { name: /^Titles of/ })).toHaveLength(2);

    fail = false;
    fireEvent.click(more);
    expect(await within(region).findByText("Heat (1972)")).toBeTruthy();
    expect(within(region).queryByText("Try again later.")).toBeNull();
  });

  it("shows an item's titles by source and adds one of the user's own", async () => {
    let detail = { ...item(), aliases: [alias()] };
    const api = mockApi(
      base({
        "GET /titles/{id}": () => ({ status: 200, body: detail }),
        "POST /titles/{id}/aliases": (call) => {
          detail = {
            ...detail,
            aliases: [
              alias({
                id: 11,
                title: (call.body as { title: string }).title,
                source: "manual",
                region: null,
              }),
              ...detail.aliases,
            ],
          };
          return { status: 200, body: detail };
        },
      }),
    );
    renderPage(<TitlesPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Titles of The Godfather" }));
    const dialog = await screen.findByRole("dialog");
    const list = await within(dialog).findByRole("list", { name: "Titles" });
    expect(within(list).getByText("IMDb")).toBeTruthy();
    expect(within(list).getByText("DE")).toBeTruthy();

    fireEvent.change(within(dialog).getByLabelText("Add a title"), {
      target: { value: "Pate, Der" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add title" }));
    expect(await within(dialog).findByText("Yours")).toBeTruthy();
    expect(api.find("POST", "/titles/1/aliases")[0]?.body).toEqual({ title: "Pate, Der" });
  });

  it("asks before a stray close drops a title being typed", async () => {
    mockApi(base());
    renderPage(<TitlesPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Titles of The Godfather" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.change(await within(dialog).findByLabelText("Add a title"), {
      target: { value: "Pate" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    answerDiscard("Keep editing");
    expect(within(dialog).getByLabelText<HTMLInputElement>("Add a title").value).toBe("Pate");
  });

  it("patches the item's row after an alias change instead of refetching every page", async () => {
    let detail = { ...item({ alias_count: 1 }), aliases: [alias()] };
    const api = mockApi(
      base({
        "GET /titles": (call) => {
          const offset = Number(call.url.searchParams.get("offset") ?? 0);
          return {
            status: 200,
            body: {
              total: 60,
              items:
                offset === 0
                  ? [
                      item(),
                      ...Array.from({ length: 49 }, (_, i) => item({ id: i + 2, title: `M ${i}` })),
                    ]
                  : Array.from({ length: 10 }, (_, i) => item({ id: i + 60, title: `N ${i}` })),
            },
          };
        },
        "GET /titles/{id}": () => ({ status: 200, body: detail }),
        "POST /titles/{id}/aliases": () => {
          detail = {
            ...detail,
            alias_count: 2,
            aliases: [alias({ id: 11, title: "Pate", source: "manual" }), ...detail.aliases],
          };
          return { status: 200, body: detail };
        },
      }),
    );
    renderPage(<TitlesPage />);
    fireEvent.click(await screen.findByText("Load more (50 of 60)"));
    await screen.findByText("N 9 (1972)");
    fireEvent.click(screen.getByRole("button", { name: "Titles of The Godfather" }));
    const dialog = await screen.findByRole("dialog");
    await within(dialog).findByText("IMDb");
    const count = (path: string) => api.find("GET", path).length;
    const before = {
      list: count("/titles"),
      detail: count("/titles/1"),
      renames: count("/titles/renames"),
    };

    fireEvent.change(within(dialog).getByLabelText("Add a title"), { target: { value: "Pate" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add title" }));
    expect(await within(dialog).findByText("Yours")).toBeTruthy();
    const items = screen.getByRole("list", { name: "Items" });
    expect(await within(items).findByText("2 language titles")).toBeTruthy();
    // Only the coverage is asked again.
    await waitFor(() => expect(count("/titles/sources")).toBeGreaterThan(1));
    expect({
      list: count("/titles"),
      detail: count("/titles/1"),
      renames: count("/titles/renames"),
    }).toEqual(before);
  });

  /** The server's list "without a language title": what an alias resolves leaves it at once. */
  function gapList() {
    const gap = Array.from({ length: 60 }, (_, i) => i + 1);
    const row = (id: number) =>
      item({ id, title: `Movie ${id}`, year: null, alias_count: 0, status: "gap" });
    const detail = (id: number) => {
      const aliases = gap.includes(id) ? [] : [alias({ id: 11, title: "Pate", source: "manual" })];
      return {
        ...row(id),
        alias_count: aliases.length,
        status: aliases.length ? "resolved" : "gap",
        aliases,
      };
    };
    const api = mockApi(
      base({
        "GET /titles": (call) => {
          const offset = Number(call.url.searchParams.get("offset") ?? 0);
          return {
            status: 200,
            body: { total: gap.length, items: gap.slice(offset, offset + 50).map(row) },
          };
        },
        "GET /titles/{id}": (_, { id }) => ({ status: 200, body: detail(Number(id)) }),
        "POST /titles/{id}/aliases": (_, { id }) => {
          gap.splice(gap.indexOf(Number(id)), 1);
          return { status: 200, body: detail(Number(id)) };
        },
        "DELETE /titles/{id}/aliases/{alias_id}": (_, { id }) => {
          gap.unshift(Number(id));
          return { status: 200, body: detail(Number(id)) };
        },
      }),
    );
    renderPage(<TitlesPage />, { path: "/?status=gap" });
    return api;
  }

  async function addTitleToMovie3() {
    fireEvent.click(await screen.findByRole("button", { name: "Titles of Movie 3" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.change(await within(dialog).findByLabelText("Add a title"), {
      target: { value: "Pate" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add title" }));
    await within(dialog).findByText("Yours");
    return dialog;
  }

  it("loses no title when an alias takes one out of a status filter", async () => {
    const api = gapList();
    const dialog = await addTitleToMovie3();
    const asked = api.find("GET", "/titles").length;
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

    // Gone from the list as from the server's, so the next page starts at the right row.
    const items = screen.getByRole("list", { name: "Items" });
    expect(within(items).queryByText("Movie 3")).toBeNull();
    expect(api.find("GET", "/titles")).toHaveLength(asked);
    fireEvent.click(screen.getByRole("button", { name: "Load more (49 of 59)" }));
    expect(await within(items).findByText("Movie 51")).toBeTruthy();
    expect(api.find("GET", "/titles").at(-1)?.url.searchParams.get("offset")).toBe("49");
    await within(items).findByText("Movie 60");
    expect(within(items).getAllByRole("listitem")).toHaveLength(59);
  });

  it("loses no title when deleting an alias takes one out of a search", async () => {
    // Sixty titles match "pate" only through the user's own alias "Pate".
    const hits = Array.from({ length: 60 }, (_, i) => i + 1);
    const row = (id: number) =>
      item({ id, title: `Movie ${id}`, year: null, alias_count: 1, status: "resolved" });
    const detail = (id: number) => {
      const aliases = hits.includes(id) ? [alias({ id: 11, title: "Pate", source: "manual" })] : [];
      return { ...row(id), alias_count: aliases.length, status: "gap", aliases };
    };
    const api = mockApi(
      base({
        "GET /titles": (call) => {
          const offset = Number(call.url.searchParams.get("offset") ?? 0);
          return {
            status: 200,
            body: { total: hits.length, items: hits.slice(offset, offset + 50).map(row) },
          };
        },
        "GET /titles/{id}": (_, { id }) => ({ status: 200, body: detail(Number(id)) }),
        "DELETE /titles/{id}/aliases/{alias_id}": (_, { id }) => {
          hits.splice(hits.indexOf(Number(id)), 1);
          return { status: 200, body: detail(Number(id)) };
        },
      }),
    );
    renderPage(<TitlesPage />, { path: "/?q=pate" });
    fireEvent.click(await screen.findByRole("button", { name: "Titles of Movie 3" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(await within(dialog).findByRole("button", { name: "Delete Pate" }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete" }));
    await within(dialog).findByText("No language titles yet");
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

    const items = screen.getByRole("list", { name: "Items" });
    expect(within(items).queryByText("Movie 3")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Load more (49 of 59)" }));
    expect(await within(items).findByText("Movie 51")).toBeTruthy();
    expect(api.find("GET", "/titles").at(-1)?.url.searchParams.get("offset")).toBe("49");
  });

  it("keeps a title in the shared-name list when an alias changes", async () => {
    // Sharing a title is no status of the detail: an alias says nothing about leaving this list.
    const rows = [1, 2, 3].map((id) =>
      item({ id, title: `Movie ${id}`, year: null, alias_count: 0, status: "gap" }),
    );
    const detail = (id: number, aliases: ReturnType<typeof alias>[]) => ({
      ...rows[id - 1],
      alias_count: aliases.length,
      status: aliases.length ? "resolved" : "gap",
      aliases,
    });
    mockApi(
      base({
        "GET /titles": { status: 200, body: { total: 3, items: rows } },
        "GET /titles/{id}": (_, { id }) => ({ status: 200, body: detail(Number(id), []) }),
        "POST /titles/{id}/aliases": (_, { id }) => ({
          status: 200,
          body: detail(Number(id), [alias({ id: 11, title: "Pate", source: "manual" })]),
        }),
      }),
    );
    renderPage(<TitlesPage />, { path: "/?status=ambiguous" });
    const dialog = await addTitleToMovie3();
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    const items = screen.getByRole("list", { name: "Items" });
    expect(within(items).getByText("Movie 3")).toBeTruthy();
    expect(within(items).getAllByRole("listitem")).toHaveLength(3);
    expect(screen.getByText(/3 titles match/)).toBeTruthy();
  });

  it("brings a title back when its alias goes again", async () => {
    gapList();
    const dialog = await addTitleToMovie3();
    fireEvent.click(within(dialog).getByRole("button", { name: "Delete Pate" }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete" }));
    await within(dialog).findByText("No language titles yet");
    const items = screen.getByRole("list", { name: "Items", hidden: true });
    expect(await within(items).findByText("Movie 3")).toBeTruthy();
  });

  it("blocks a fetched title after a confirmation, and deletes the user's own", async () => {
    const api = mockApi(
      base({
        "GET /titles/{id}": {
          status: 200,
          body: {
            ...item(),
            aliases: [
              alias(),
              alias({ id: 11, title: "Meiner", source: "manual", region: null }),
              alias({ id: 12, title: "Falsch", blocked: true }),
            ],
          },
        },
        // The answer is the item's detail after the change.
        "DELETE /titles/{id}/aliases/{alias_id}": {
          status: 200,
          body: {
            ...item(),
            aliases: [
              alias({ blocked: true }),
              alias({ id: 11, title: "Meiner", source: "manual", region: null }),
              alias({ id: 12, title: "Falsch", blocked: true }),
            ],
          },
        },
      }),
    );
    renderPage(<TitlesPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Titles of The Godfather" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(await within(dialog).findByRole("button", { name: "Block Der Pate" }));
    fireEvent.click(await screen.findByRole("button", { name: "Block" }));
    await waitFor(() => expect(api.find("DELETE", "/titles/1/aliases/10")).toHaveLength(1));
    expect(within(dialog).getByRole("button", { name: "Delete Meiner" })).toBeTruthy();
    // A blocked title's button is named for what it does.
    expect(within(dialog).getByRole("button", { name: "Lift block on Falsch" })).toBeTruthy();
  });

  it("asks to lift a block with a primary button, not a red one", async () => {
    const api = mockApi(
      base({
        "GET /titles/{id}": {
          status: 200,
          body: { ...item(), aliases: [alias({ id: 12, title: "Falsch", blocked: true })] },
        },
        "DELETE /titles/{id}/aliases/{alias_id}": { status: 200, body: { ...item(), aliases: [] } },
      }),
    );
    renderPage(<TitlesPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Titles of The Godfather" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(await within(dialog).findByRole("button", { name: "Lift block on Falsch" }));
    const confirm = await screen.findByRole("alertdialog", { name: "Lift this block?" });
    const lift = within(confirm).getByRole("button", { name: "Lift block" });
    expect(lift.className).toMatch(/primary/);
    expect(lift.className).not.toMatch(/danger/);
    fireEvent.click(lift);
    await waitFor(() => expect(api.find("DELETE", "/titles/1/aliases/12")).toHaveLength(1));
  });

  it("shows why a title was refused", async () => {
    mockApi(
      base({
        "POST /titles/{id}/aliases": {
          status: 400,
          body: apiError(
            "invalid",
            "The title is too short or too generic to match releases safely.",
          ),
        },
        "GET /titles/{id}": { status: 200, body: { ...item(), aliases: [] } },
      }),
    );
    renderPage(<TitlesPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Titles of The Godfather" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.change(await within(dialog).findByLabelText("Add a title"), {
      target: { value: "Die" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add title" }));
    expect(await within(dialog).findByText(/too short or too generic/)).toBeTruthy();
  });

  it("tries a release name against an instance that uses language titles", async () => {
    const api = mockApi(
      base({
        "POST /titles/match": {
          status: 200,
          body: {
            result: "rename",
            media_id: 1,
            item_title: "The Godfather",
            key: "der pate",
            renamed: "The.Godfather.1972.German.DL-GRP",
            reason: null,
            rewrite: "log",
          },
        },
      }),
    );
    renderPage(<TitlesPage />);
    const tester = await screen.findByRole("region", { name: "Try a release name" });
    const instances = await within(tester).findAllByRole("option");
    expect(instances.map((o) => o.textContent)).toEqual(["Radarr"]);
    fireEvent.change(within(tester).getByLabelText("Release name"), {
      target: { value: "Der.Pate.1972.German.DL-GRP" },
    });
    fireEvent.click(within(tester).getByRole("button", { name: "Check" }));
    expect(await within(tester).findByText("Would be renamed.")).toBeTruthy();
    expect(within(tester).getByText("The.Godfather.1972.German.DL-GRP")).toBeTruthy();
    expect(
      within(tester).getByText(/only recorded: this instance is set to only record/),
    ).toBeTruthy();
    expect(api.find("POST", "/titles/match")[0]?.body).toEqual({
      instance_id: 1,
      release_title: "Der.Pate.1972.German.DL-GRP",
    });
    // A verdict never stands beside a name it was not given for.
    fireEvent.change(within(tester).getByLabelText("Release name"), {
      target: { value: "Der.Pate.1972.German.DL-OTHER" },
    });
    expect(within(tester).queryByText("Would be renamed.")).toBeNull();
  });

  it("tells you to switch the feature on when no instance uses it", async () => {
    mockApi(base({ "GET /instances": { status: 200, body: [off] } }));
    renderPage(<TitlesPage />);
    expect(await screen.findByText(/Switch on “Use language titles”/)).toBeTruthy();
    // The only instance: straight to its settings.
    const link = screen.getByRole("link", { name: "the settings of Sonarr" });
    expect(link.getAttribute("href")).toBe("/instances/2?tab=settings");
  });

  it("points to the instances when several could switch the feature on", async () => {
    mockApi(
      base({
        "GET /instances": {
          status: 200,
          body: [off, instance({ id: 3, name: "Radarr 4K" })],
        },
      }),
    );
    renderPage(<TitlesPage />);
    const link = await screen.findByRole("link", { name: "an instance's settings" });
    expect(link.getAttribute("href")).toBe("/instances");
  });

  it("links the instance of each item and each rename to its page", async () => {
    mockApi(
      base({
        "GET /titles": {
          status: 200,
          body: {
            total: 2,
            items: [item(), item({ id: 2, instance_id: 2, title: "Breaking Bad", kind: "series" })],
          },
        },
        "GET /titles/renames": {
          status: 200,
          body: [
            {
              at: 1_700_000_000,
              instance_id: 2,
              media_id: 2,
              applied: true,
              original: "Breaking.Bad.S01E01-GRP",
              renamed: "Breaking.Bad.S01E01-GRP",
            },
          ],
        },
      }),
    );
    renderPage(<TitlesPage />);
    const items = await screen.findByRole("list", { name: "Items" });
    const href = (el: HTMLElement, name: string) =>
      within(el).getByRole("link", { name }).getAttribute("href");
    await within(items).findByRole("link", { name: "Radarr" });
    expect(href(items, "Radarr")).toBe("/instances/1");
    expect(href(items, "Sonarr")).toBe("/instances/2");
    const renames = await screen.findByRole("list", { name: "Renames" });
    expect(href(renames, "Sonarr")).toBe("/instances/2");
  });

  it("lists the recent renames, real and recorded", async () => {
    mockApi(
      base({
        "GET /titles/renames": {
          status: 200,
          body: [
            {
              at: 1_700_000_000,
              instance_id: 1,
              media_id: 1,
              applied: true,
              original: "Der.Pate.1972-GRP",
              renamed: "The.Godfather.1972-GRP",
            },
            {
              at: 1_700_000_100,
              instance_id: 1,
              media_id: 1,
              applied: false,
              original: "Der.Pate.1972-X",
              renamed: "The.Godfather.1972-X",
            },
          ],
        },
      }),
    );
    renderPage(<TitlesPage />);
    const list = await screen.findByRole("list", { name: "Renames" });
    expect(within(list).getByText("Renamed")).toBeTruthy();
    expect(within(list).getByText("Would rename")).toBeTruthy();
    expect(within(list).getByText("Der.Pate.1972-GRP")).toBeTruthy();
    expect([...list.querySelectorAll("time")].map((t) => t.dateTime)).toEqual([
      new Date(1_700_000_000_000).toISOString(),
      new Date(1_700_000_100_000).toISOString(),
    ]);
  });
});

describe("titles queries", () => {
  it("cancel their requests once nothing on screen reads them any more", async () => {
    const seen: Request[] = [];
    vi.stubGlobal("fetch", (r: Request) => {
      seen.push(r);
      return new Promise<Response>(() => {});
    });
    function Readers() {
      useTitles({ instance: "", status: "", text: "" });
      useTitle(1);
      useTitleSources();
      useRenames();
      return null;
    }
    const view = renderPage(<Readers />);
    const paths = ["/titles", "/titles/1", "/titles/sources", "/titles/renames"];
    const requests = () =>
      paths.map((p) => seen.find((r) => new URL(r.url).pathname.endsWith(`/api/v1${p}`)));
    await waitFor(() => expect(requests().every(Boolean)).toBe(true));
    expect(requests().map((r) => r?.signal.aborted)).toEqual(paths.map(() => false));
    view.unmount();
    expect(requests().map((r) => r?.signal.aborted)).toEqual(paths.map(() => true));
  });
});
