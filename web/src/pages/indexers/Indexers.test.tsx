import { focusManager, QueryClientProvider } from "@tanstack/react-query";
import { answerDiscard } from "../../test/discard";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { describe, expect, it, vi } from "vitest";
import { makeQueryClient } from "../../app/App";
import { indexer, instance } from "../../test/fixtures";
import { ui } from "../../components/ui";
import { apiError, mockApi } from "../../test/mockApi";
import { IndexersCard } from "../instances/IndexersCard";
import { currentLocation, renderApp, renderPage } from "../../test/render";
import { CachePage } from "./CachePage";
import { ImportPage } from "./ImportPage";
import { IndexerForm } from "./IndexerForm";
import { IndexersPage } from "./IndexersPage";
import { usageText } from "./Health";
import {
  useCacheStats,
  useIndexers,
  useIndexerStats,
  useProxyKeyStatus,
  useSyncSettings,
} from "./queries";
import { SyncPage } from "./SyncPage";

const KEY = "UPSTREAM-SECRET-KEY";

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

/** Holds `method path` requests until the returned function is called. */
function hold(api: ReturnType<typeof mockApi>, method: string, path: string) {
  let release = () => {};
  const gate = new Promise<void>((r) => (release = r));
  const answer = api.fetch.getMockImplementation();
  if (!answer) throw new Error("mockApi has no fetch implementation");
  api.fetch.mockImplementation(async (input: Request | string, init?: RequestInit) => {
    const req = input instanceof Request ? input : new Request(input, init);
    if (req.method === method && new URL(req.url).pathname.endsWith(`/api/v1${path}`)) await gate;
    return answer(req);
  });
  return () => release();
}

const link = (over = {}) => ({
  indexer_id: 1,
  instance_id: 1,
  enabled: true,
  categories: [],
  enable_rss: true,
  enable_auto: true,
  enable_interactive: true,
  titles_expand: true,
  min_seeders: 1,
  priority: null,
  tags: [],
  arr_indexer_id: null,
  last_synced_at: null,
  last_sync_error: null,
  proxy_path: "/torznab/1/1",
  ...over,
});

describe("navigation", () => {
  it("sorts pages into tasks, setup last, and opens the task of the current page", async () => {
    mockApi({
      "GET /auth/me": { status: 200, body: { kind: "user", name: "admin" } },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
    });
    renderApp("/indexers");
    const indexing = await screen.findByRole("list", { name: "Indexing" });
    const names = (g: HTMLElement) =>
      within(g)
        .getAllByRole("link")
        .map((l) => l.textContent);
    expect(names(indexing)).toEqual([
      "Indexers",
      "Manual search",
      "Index sync",
      "Release filter",
      "Language titles",
      "Cache and health",
      "Indexer statistics",
      "Smart indexing flow",
      "Answer statistics",
    ]);
    // The other tasks are folded; Setup is the last of them.
    const nav = screen.getAllByRole("navigation", { name: "Main" })[0] as HTMLElement;
    const tasks = within(nav)
      .getAllByRole("listitem")
      .filter((li) => li.parentElement === nav.firstElementChild)
      .map((li) => (li.firstElementChild as HTMLElement).textContent);
    expect(tasks.at(-1)).toBe("Setup");
    const setup = within(nav).getByRole("button", { name: "Setup" });
    expect(setup.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(setup);
    expect(names(within(nav).getByRole("list", { name: "Setup" }))).toEqual([
      "Instances",
      "Settings",
      "Logs",
    ]);
  });
});

describe("indexers page", () => {
  it("shows each indexer's last week from one request, and the list without it", async () => {
    const day = (queries: number, cache_hits: number, failed: number) => ({
      date: "2026-11-01",
      queries,
      cache_hits,
      failed,
      grabs: 0,
      stale_served: 0,
    });
    const api = mockApi({
      "GET /indexers": { status: 200, body: [indexer(), indexer({ id: 2, name: "Quiet" })] },
      "GET /indexers/stats": {
        status: 200,
        body: {
          indexers: [
            {
              id: 1,
              queries: 1200,
              cache_hits: 300,
              searches_failed: 5,
              days: [day(700, 100, 5), day(500, 200, 0)],
            },
            { id: 2, queries: 0, cache_hits: 0, searches_failed: 0, days: [day(0, 0, 0)] },
          ],
        },
      },
    });
    renderPage(<IndexersPage />);
    expect(
      await screen.findByText("Last 7 days: 1,200 queried, 300 from the cache, 5 failed"),
    ).toBeTruthy();
    expect(screen.getByText("Last 7 days: 0 queried, 0 from the cache, 0 failed")).toBeTruthy();
    // A week with nothing in it draws no flat lines.
    expect(screen.getAllByRole("img", { name: /^Per day:/ })).toHaveLength(1);
    expect(api.find("GET", "/indexers/stats")).toHaveLength(1);
    expect(api.find("GET", "/indexers/stats")[0]?.url.searchParams.get("days")).toBe("7");
  });

  it("keeps the list when the week cannot be loaded", async () => {
    mockApi({
      "GET /indexers": { status: 200, body: [indexer()] },
      "GET /indexers/stats": { status: 500, body: apiError("internal") },
    });
    renderPage(<IndexersPage />);
    expect(await screen.findByRole("heading", { name: indexer().name })).toBeTruthy();
    expect(screen.queryByText(/Last 7 days/)).toBeNull();
  });

  it("lists indexers with their health and never shows a key", async () => {
    mockApi({
      "GET /indexers": {
        status: 200,
        body: [
          indexer({ links: [link()], last_ok_at: 100 }),
          indexer({
            id: 2,
            name: "Tracker",
            protocol: "torrent",
            state: "disabled",
            last_error: "indexer_auth_failed",
          }),
          indexer({
            id: 3,
            name: "Backup",
            state: "degraded",
            last_error: "indexer_error",
            backoff_until: 4_000_000_000,
          }),
          indexer({ id: 4, name: "Idle", enabled: false }),
        ],
      },
    });
    renderPage(<IndexersPage />);
    const list = await screen.findByRole("list", { name: "Indexer list" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(4);
    expect(within(list).getByText("Used by 1 instance")).toBeTruthy();
    expect(within(list).getByText("Key refused")).toBeTruthy();
    expect(
      within(list).getByText(/The indexer refused the API key\. It is tried again later/),
    ).toBeTruthy();
    expect(within(list).getByText("Backing off")).toBeTruthy();
    expect(within(list).getByText("Off")).toBeTruthy();
    expect(document.body.textContent).not.toContain(KEY);
    expectLabelsInNames(document.body);
    // A relative time also gives the exact one.
    const answered = within(list)
      .getByText(/Last answered/)
      .querySelector("time");
    expect(answered?.getAttribute("dateTime")).toBe(new Date(100_000).toISOString());
    const retry = within(list)
      .getByText(/Retrying/)
      .querySelector("time");
    expect(retry?.getAttribute("dateTime")).toBe(new Date(4_000_000_000_000).toISOString());
    // The page polls and the retry time counts down: no live region reads it out each time.
    for (const region of screen.queryAllByRole("status")) {
      expect(region.textContent).not.toMatch(/Retrying|refused the API key/);
    }
  });

  it("does not say a backoff that has passed is still retrying", async () => {
    mockApi({
      "GET /indexers": {
        status: 200,
        body: [
          indexer({ state: "degraded", last_error: "indexer_unreachable", backoff_until: 100 }),
        ],
      },
    });
    renderPage(<IndexersPage />);
    const error = await screen.findByText(/could not reach the indexer/);
    expect(error.textContent).not.toMatch(/Retrying/);
    expect(error.textContent).toMatch(/Retries with the next request\./);
  });

  it("polls indexer health while a page shows it", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const api = mockApi({
      "GET /indexers": { status: 200, body: [indexer()] },
      "GET /cache": { status: 200, body: { entries: 0, bytes: 0, max_bytes: 1, hits: 0 } },
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
      "GET /instances/{id}/indexer-sync": { status: 200, body: SYNC_OFF },
      "GET /instances/{id}/proxy-key": { status: 200, body: { configured: false } },
    });
    for (const page of [<IndexersPage key="i" />, <CachePage key="c" />, <SyncPage key="s" />]) {
      api.calls.length = 0;
      const view = renderPage(page);
      await waitFor(() => expect(api.find("GET", "/indexers").length).toBeGreaterThan(0));
      // Every part of the page has mounted and read the list once.
      await act(() => vi.advanceTimersByTimeAsync(1_000));
      const loaded = api.find("GET", "/indexers").length;
      await act(() => vi.advanceTimersByTimeAsync(30_000));
      expect(api.find("GET", "/indexers")).toHaveLength(loaded + 1);
      view.unmount();
    }
  });

  it("keeps the list when a poll fails", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let lists = 0;
    mockApi({
      "GET /indexers": () =>
        ++lists === 1
          ? { status: 200, body: [indexer()] }
          : { status: 500, body: apiError("internal") },
    });
    renderPage(<IndexersPage />);
    const list = await screen.findByRole("list", { name: "Indexer list" });
    await act(() => vi.advanceTimersByTimeAsync(30_000));
    expect(lists).toBe(2);
    expect(within(list).getByText("NZBs")).toBeTruthy();
    expect(screen.queryByText("Could not load this")).toBeNull();
  });

  it("explains an empty list and offers to add the first indexer", async () => {
    mockApi({ "GET /indexers": { status: 200, body: [] } });
    renderPage(<IndexersPage />);
    expect(await screen.findByText("No indexers yet")).toBeTruthy();
  });

  it("opens the Prowlarr import from a button, not the sidebar", async () => {
    mockApi({
      "GET /auth/me": { status: 200, body: { kind: "user", name: "admin" } },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
      "GET /indexers": { status: 200, body: [] },
    });
    renderApp("/indexers");
    const sidebar = await screen.findByRole("list", { name: "Indexing" });
    expect(within(sidebar).queryByRole("link", { name: /Prowlarr/ })).toBeNull();
    fireEvent.click(await screen.findByRole("link", { name: "Import from Prowlarr" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Prowlarr import" })).toBeTruthy();
  });

  it("adds an indexer: validates first, sends the key once, refreshes the list", async () => {
    let created = false;
    const api = mockApi({
      "GET /indexers": () => ({ status: 200, body: created ? [indexer()] : [] }),
      "POST /indexers": () => {
        created = true;
        return { status: 201, body: indexer() };
      },
    });
    renderPage(<IndexersPage />);
    const [add] = await screen.findAllByRole("button", { name: "Add indexer" });
    fireEvent.click(add as HTMLElement);
    const dialog = await screen.findByRole("dialog");
    const key = within(dialog).getByLabelText<HTMLInputElement>("Indexer API key");
    expect(key.type).toBe("password");

    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByText("Use 1–64 characters.")).toBeTruthy();
    expect(
      within(dialog).getByText("Enter a URL starting with https:// (or http://)."),
    ).toBeTruthy();
    expect(within(dialog).getByText("Enter the indexer's API key.")).toBeTruthy();
    expect(api.find("POST", "/indexers")).toHaveLength(0);

    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "NZBs" } });
    fireEvent.change(within(dialog).getByLabelText("Indexer address"), {
      target: { value: "http://nzbs.lan" },
    });
    expect(within(dialog).getByText(/Plain HTTP needs/)).toBeTruthy();
    fireEvent.click(within(dialog).getByLabelText("Allow plain HTTP"));
    fireEvent.change(key, { target: { value: KEY } });
    fireEvent.change(within(dialog).getByLabelText("Account ends on (optional)"), {
      target: { value: "2027-03-01" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));

    await waitFor(() => expect(api.find("POST", "/indexers")).toHaveLength(1));
    expect(api.find("POST", "/indexers")[0]?.body).toEqual({
      name: "NZBs",
      protocol: "usenet",
      base_url: "http://nzbs.lan",
      api_path: "/api",
      allow_http: true,
      enabled: true,
      priority: 25,
      timeout_s: 20,
      min_interval_ms: 0,
      max_concurrent: 2,
      rss_prefetch_minutes: null,
      cache_max_age_minutes: null,
      ignores_ids: false,
      identify_as_sonarr: false,
      multi_languages: [],
      account_ends_on: "2027-03-01",
      queries_unit: "day",
      grabs_unit: "day",
      use_reported_limits: false,
      api_key: KEY,
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(await screen.findByRole("list", { name: "Indexer list" })).toBeTruthy();
    expect(document.body.textContent).not.toContain(KEY);
  });

  it("drops the save error once the form is edited, as the other forms do", async () => {
    mockApi({
      "GET /indexers": { status: 200, body: [] },
      "POST /indexers": { status: 409, body: apiError("conflict", "That name is taken.") },
    });
    renderPage(<IndexersPage />);
    const [add] = await screen.findAllByRole("button", { name: "Add indexer" });
    fireEvent.click(add as HTMLElement);
    const dialog = await screen.findByRole("dialog");
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "NZBs" } });
    fireEvent.change(within(dialog).getByLabelText("Indexer address"), {
      target: { value: "https://nzbs.example" },
    });
    fireEvent.change(within(dialog).getByLabelText("Indexer API key"), { target: { value: KEY } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByText("That name is taken.")).toBeTruthy();
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "NZBs 2" } });
    expect(within(dialog).queryByText("That name is taken.")).toBeNull();
  });

  it("edits without the stored key, tests with it, and asks for the key when the URL moves", async () => {
    const api = mockApi({
      "POST /indexers/test": {
        status: 200,
        body: {
          ok: true,
          caps: {
            modes: ["search", "movie-search"],
            categories: [{ id: 2000, name: "Movies", subs: [] }],
          },
        },
      },
      "PUT /indexers/{id}": { status: 200, body: indexer() },
      "GET /indexers": { status: 200, body: [indexer()] },
    });
    renderPage(<IndexerForm indexer={indexer()} open onOpenChange={() => {}} />);
    const key = screen.getByLabelText<HTMLInputElement>("Indexer API key");
    expect(key.value).toBe("");
    expect(screen.getByText("A key is stored. Enter a new one to replace it.")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Test indexer" }));
    expect(await screen.findByText(/Works · text and movie search · 1 category$/)).toBeTruthy();
    expect(api.find("POST", "/indexers/test")[0]?.body).toEqual({
      base_url: "https://nzbs.example.com",
      api_path: "/api",
      allow_http: false,
      timeout_s: 20,
      identify_as_sonarr: false,
      indexer_id: 1,
    });

    fireEvent.change(screen.getByLabelText("Indexer address"), {
      target: { value: "https://other.example.com" },
    });
    expect(
      screen.queryByText("Changing the address, API path or protocol needs the API key again."),
    ).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(
      await screen.findByText(
        "Changing the address, API path or protocol needs the API key again.",
      ),
    ).toBeTruthy();
    expect(api.find("PUT", "/indexers/1")).toHaveLength(0);
    fireEvent.click(screen.getByRole("button", { name: "Test indexer" }));
    expect(api.find("POST", "/indexers/test")).toHaveLength(1);
  });

  it("says why it cannot test yet instead of greying the button out", async () => {
    const api = mockApi({ "POST /indexers/test": { status: 200, body: { ok: true } } });
    renderPage(<IndexerForm indexer={null} open onOpenChange={() => {}} />);
    const testButton = screen.getByRole<HTMLButtonElement>("button", { name: "Test indexer" });
    expect(testButton.disabled).toBe(false);
    expect(screen.queryByText("Enter the indexer's API key.")).toBeNull();

    fireEvent.click(testButton);
    expect(screen.getByText("Enter a URL starting with https:// (or http://).")).toBeTruthy();
    expect(screen.getByText("Enter the indexer's API key.")).toBeTruthy();
    expect(screen.getByLabelText("Indexer API key").getAttribute("aria-invalid")).toBe("true");
    // The name does not matter for a test, so it is not marked yet.
    expect(screen.queryByText("Use 1–64 characters.")).toBeNull();
    expect(api.find("POST", "/indexers/test")).toHaveLength(0);

    fireEvent.change(screen.getByLabelText("Indexer address"), {
      target: { value: "https://nzbs.example.com" },
    });
    fireEvent.change(screen.getByLabelText("Indexer API key"), { target: { value: KEY } });
    fireEvent.click(testButton);
    await waitFor(() => expect(api.find("POST", "/indexers/test")).toHaveLength(1));
  });

  it("explains why a test failed without echoing the URL", async () => {
    mockApi({
      "POST /indexers/test": {
        status: 200,
        body: {
          ok: false,
          code: "indexer_auth_failed",
          message: "The indexer refused the API key.",
        },
      },
    });
    renderPage(<IndexerForm indexer={indexer()} open onOpenChange={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: "Test indexer" }));
    expect(await screen.findByText(/refused the API key\. It is tried again later/)).toBeTruthy();
  });

  it("deletes after a confirmation", async () => {
    const api = mockApi({
      "GET /indexers": { status: 200, body: [indexer()] },
      "DELETE /indexers/{id}": { status: 204 },
    });
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Delete NZBs" }));
    expect(api.find("DELETE", "/indexers/1")).toHaveLength(0);
    fireEvent.click(await screen.findByRole("button", { name: "Delete indexer" }));
    await waitFor(() => expect(api.find("DELETE", "/indexers/1")).toHaveLength(1));
  });

  it("links an indexer to an instance with categories, and unlinks it", async () => {
    const api = mockApi({
      "GET /indexers": { status: 200, body: [indexer({ protocol: "torrent" })] },
      "GET /instances": {
        status: 200,
        body: [
          instance({ id: 1, name: "Movies" }),
          instance({ id: 2, name: "Shows", kind: "sonarr" }),
        ],
      },
      "PUT /instances/{id}/indexers/{indexer_id}": { status: 200, body: link() },
      "DELETE /instances/{id}/indexers/{indexer_id}": { status: 204 },
    });
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Instances for NZBs" }));
    const dialog = await screen.findByRole("dialog");
    expect(await within(dialog).findByText("Movies")).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Link Movies" }));
    fireEvent.click(await within(dialog).findByLabelText("2040 Movies / HD"));
    fireEvent.change(within(dialog).getByLabelText("Minimum seeders"), { target: { value: "3" } });
    fireEvent.click(within(dialog).getByLabelText("RSS sync"));
    fireEvent.click(within(dialog).getByLabelText(/^Language title searches/));
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/instances/1/indexers/1")).toHaveLength(1));
    expect(api.find("PUT", "/instances/1/indexers/1")[0]?.body).toEqual({
      enabled: true,
      categories: [2040],
      enable_rss: false,
      enable_auto: true,
      enable_interactive: true,
      titles_expand: false,
      min_seeders: 3,
      tags: [],
    });
  });
});

const SYNC_OFF = {
  level: "off",
  proxy_url: null,
  drift_check_hours: 6,
  purge_before_hunt: true,
  last_run_at: null,
  last_result: null,
};

describe("links between the pages", () => {
  const href = (name: string, root: HTMLElement = document.body) =>
    within(root).getByRole("link", { name }).getAttribute("href");

  it("points an empty indexer list at the sync page", async () => {
    mockApi({ "GET /indexers": { status: 200, body: [] } });
    renderPage(<IndexersPage />);
    await screen.findByText("No indexers yet");
    expect(href("Index sync page")).toBe("/indexers/sync");
  });

  it("points the link dialog at the sync page", async () => {
    mockApi({
      "GET /indexers": { status: 200, body: [indexer()] },
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
    });
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Instances for NZBs" }));
    const dialog = await screen.findByRole("dialog");
    expect(href("Index sync page", dialog)).toBe("/indexers/sync");
  });

  it("points a sync card at its instance and, with nothing linked, at the indexers", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [instance({ id: 3, name: "Movies" })] },
      "GET /indexers": { status: 200, body: [] },
      "GET /instances/{id}/proxy-key": { status: 200, body: { configured: false } },
      "GET /instances/{id}/indexer-sync": { status: 200, body: SYNC_OFF },
    });
    renderPage(<SyncPage />);
    const card = await screen.findByLabelText("Index sync for Movies");
    expect(await within(card).findByText(/No indexer is linked to Movies/)).toBeTruthy();
    expect(href("Movies", card)).toBe("/instances/3");
    expect(href("Indexers page", card)).toBe("/indexers");
  });
});

describe("loading and failures", () => {
  it("offers a retry in the link dialog when the instances fail to load", async () => {
    let fail = true;
    mockApi({
      "GET /indexers": { status: 200, body: [indexer()] },
      "GET /instances": () =>
        fail
          ? { status: 500, body: apiError("internal") }
          : { status: 200, body: [instance({ id: 1, name: "Movies" })] },
    });
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Instances for NZBs" }));
    const dialog = await screen.findByRole("dialog");
    const retry = await within(dialog).findByRole("button", { name: "Retry" });
    expect(within(dialog).getByRole("alert")).toBeTruthy();
    fail = false;
    fireEvent.click(retry);
    expect(await within(dialog).findByRole("button", { name: "Link Movies" })).toBeTruthy();
  });

  it("does not claim nothing is linked or no key exists when they fail to load", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
      "GET /indexers": { status: 500, body: apiError("internal") },
      "GET /instances/{id}/indexer-sync": { status: 200, body: SYNC_OFF },
      "GET /instances/{id}/proxy-key": { status: 500, body: apiError("internal") },
    });
    renderPage(<SyncPage />);
    const card = await screen.findByLabelText("Index sync for Movies");
    await waitFor(() =>
      expect(within(card).getAllByRole("button", { name: "Retry" })).toHaveLength(2),
    );
    expect(within(card).getByText("Could not load the key's state")).toBeTruthy();
    expect(within(card).queryByText(/No indexer is linked/)).toBeNull();
    expect(within(card).queryByText(/No key yet/)).toBeNull();
    // A key may exist: replacing it must still warn that the old one stops working.
    expect(within(card).getByRole("button", { name: "Rotate key of Movies" })).toBeTruthy();
  });

  it("says it is loading the links and the key instead of that there are none", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
      "GET /instances/{id}/indexer-sync": { status: 200, body: SYNC_OFF },
    });
    // The indexers and the key never answer.
    const real = globalThis.fetch;
    vi.stubGlobal("fetch", (r: Request) =>
      /\/(indexers|proxy-key)$/.test(new URL(r.url).pathname)
        ? new Promise<Response>(() => {})
        : real(r),
    );
    renderPage(<SyncPage />);
    const card = await screen.findByLabelText("Index sync for Movies");
    await within(card).findByText("Loading the linked indexers…");
    await within(card).findByText("Loading the key's state…");
    expect(within(card).queryByText(/No indexer is linked/)).toBeNull();
    expect(within(card).queryByText(/No key yet/)).toBeNull();
  });

  it("offers a retry when the cache page cannot load the indexers", async () => {
    mockApi({
      "GET /cache": { status: 200, body: { entries: 0, bytes: 0, max_bytes: 1, hits: 0 } },
      "GET /indexers": { status: 500, body: apiError("internal") },
    });
    renderPage(<CachePage />);
    const health = await screen.findByRole("region", { name: "Indexer health" });
    expect(await within(health).findByRole("button", { name: "Retry" })).toBeTruthy();
  });
});

describe("link form", () => {
  const routes = (put: () => void = () => {}) => ({
    "GET /indexers": { status: 200, body: [indexer()] },
    "GET /instances": {
      status: 200,
      body: [instance({ id: 1, name: "Movies" }), instance({ id: 2, name: "Shows" })],
    },
    "PUT /instances/{id}/indexers/{indexer_id}": () => {
      put();
      return { status: 200, body: link() };
    },
  });

  it("goes back to the list without saving, and keeps the keyboard's place", async () => {
    const api = mockApi(routes());
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Instances for NZBs" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(await within(dialog).findByRole("button", { name: "Link Shows" }));
    // The form says which instance it edits, and holds focus.
    const heading = await within(dialog).findByRole("heading", { name: "Shows" });
    await waitFor(() => expect(document.activeElement).toBe(heading));

    fireEvent.click(within(dialog).getByRole("button", { name: "Back" }));
    const back = await within(dialog).findByRole("button", { name: "Link Shows" });
    await waitFor(() => expect(document.activeElement).toBe(back));
    expect(api.find("PUT", "/instances/2/indexers/1")).toHaveLength(0);
  });

  it("returns focus to the instance's row after saving", async () => {
    mockApi(routes());
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Instances for NZBs" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(await within(dialog).findByRole("button", { name: "Link Movies" }));
    fireEvent.click(await within(dialog).findByRole("button", { name: "Save" }));
    await waitFor(() =>
      expect(document.activeElement?.getAttribute("aria-label")).toMatch(/^(Link|Edit) Movies$/),
    );
  });
});

describe("link dialog while saving", () => {
  it("cannot be closed or left while a save runs", async () => {
    let release = () => {};
    const held = new Promise<void>((r) => (release = r));
    const api = mockApi({
      "GET /indexers": { status: 200, body: [indexer()] },
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
      "PUT /instances/{id}/indexers/{indexer_id}": { status: 200, body: link() },
    });
    vi.stubGlobal("fetch", async (r: Request) => {
      if (r.method === "PUT") await held;
      return api.fetch(r);
    });
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Instances for NZBs" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(await within(dialog).findByRole("button", { name: "Link Movies" }));
    fireEvent.click(await within(dialog).findByRole("button", { name: "Save" }));
    await waitFor(() =>
      expect(within(dialog).getByRole("button", { name: "Back" })).toHaveProperty("disabled", true),
    );
    expect(within(dialog).getByRole("button", { name: "Close" })).toHaveProperty("disabled", true);
    release();
    expect(
      await within(dialog).findByRole("button", { name: /^(Link|Edit) Movies$/ }),
    ).toBeTruthy();
    expect(within(dialog).getByRole("button", { name: "Close" })).toHaveProperty("disabled", false);
  });
});

describe("unsaved input", () => {
  it("opens the indexer form on its name and asks before dropping a typed indexer", async () => {
    mockApi({ "GET /indexers": { status: 200, body: [] } });
    renderPage(<IndexersPage />);
    const [add] = await screen.findAllByRole("button", { name: "Add indexer" });
    fireEvent.click(add as HTMLElement);
    const dialog = await screen.findByRole("dialog");
    const name = within(dialog).getByLabelText("Name");
    expect(document.activeElement).toBe(name);

    // Nothing typed yet: closing asks nothing.
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(screen.queryByRole("alertdialog")).toBeNull();

    fireEvent.click(add as HTMLElement);
    const again = await screen.findByRole("dialog");
    fireEvent.change(within(again).getByLabelText("Indexer API key"), { target: { value: KEY } });
    fireEvent.click(within(again).getByRole("button", { name: "Close" }));
    answerDiscard("Keep editing");
    expect(screen.getByRole("dialog")).toBe(again);
    fireEvent.click(within(again).getByRole("button", { name: "Close" }));
    answerDiscard("Discard");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("keeps another indexer's dialog open when a save it was closed on lands", async () => {
    const api = mockApi({
      "GET /indexers": {
        status: 200,
        body: [indexer(), indexer({ id: 2, name: "Tracker", protocol: "torrent" })],
      },
      "PUT /indexers/{id}": { status: 200, body: indexer() },
    });
    const release = hold(api, "PUT", "/indexers/1");
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Edit NZBs" }));
    const first = await screen.findByRole("dialog", { name: "Edit NZBs" });
    fireEvent.change(within(first).getByLabelText("Name"), { target: { value: "NZBs 2" } });
    fireEvent.click(within(first).getByRole("button", { name: "Save" }));
    await waitFor(() =>
      expect(within(first).getByRole("button", { name: "Save" }).getAttribute("aria-busy")).toBe(
        "true",
      ),
    );
    // While it saves, Escape does nothing, not even ask; Chrome's second Escape closes it
    // regardless.
    fireEvent(first, new Event("cancel", { cancelable: true }));
    expect(screen.getByRole("dialog")).toBe(first);
    expect(screen.queryByRole("alertdialog")).toBeNull();
    fireEvent(first, new Event("cancel", { cancelable: false }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

    fireEvent.click(screen.getByRole("button", { name: "Edit Tracker" }));
    const second = await screen.findByRole("dialog", { name: "Edit Tracker" });
    fireEvent.change(within(second).getByLabelText("Name"), { target: { value: "Tracker 2" } });
    release();
    await waitFor(() => expect(api.find("PUT", "/indexers/1")).toHaveLength(1));
    await act(() => new Promise((r) => setTimeout(r, 50)));
    expect(screen.getByRole("dialog")).toBe(second);
    expect(within(second).getByLabelText<HTMLInputElement>("Name").value).toBe("Tracker 2");
  });

  it("has the browser ask before closing the tab on a typed indexer", async () => {
    mockApi({ "GET /indexers": { status: 200, body: [] } });
    renderPage(<IndexersPage />);
    const [add] = await screen.findAllByRole("button", { name: "Add indexer" });
    fireEvent.click(add as HTMLElement);
    const dialog = await screen.findByRole("dialog");
    /** Whether closing or reloading the tab would ask first. */
    const unloadAsks = () => {
      const e = new Event("beforeunload", { cancelable: true });
      window.dispatchEvent(e);
      return e.defaultPrevented;
    };
    expect(unloadAsks()).toBe(false);
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "NZBs" } });
    expect(unloadAsks()).toBe(true);
    // Dropped on purpose, the indexer leaves nothing to ask about.
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    answerDiscard("Discard");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(unloadAsks()).toBe(false);
  });

  it("asks before the link dialog, Back or a link drop an edited link", async () => {
    const api = mockApi({
      "GET /indexers": { status: 200, body: [indexer()] },
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
    });
    renderPage(<IndexersPage />, { path: "/indexers", route: "/indexers" });
    fireEvent.click(await screen.findByRole("button", { name: "Instances for NZBs" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(await within(dialog).findByRole("button", { name: "Link Movies" }));
    fireEvent.change(await within(dialog).findByLabelText("Tags"), { target: { value: "fast" } });

    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    answerDiscard("Keep editing");
    fireEvent.click(within(dialog).getByRole("button", { name: "Back" }));
    answerDiscard("Keep editing");
    // The description's link leaves the page, and the dialog with it: only that the browser asks.
    fireEvent.click(within(dialog).getByRole("link", { name: "Index sync page" }));
    fireEvent.click(await screen.findByRole("button", { name: "Stay" }));
    expect(currentLocation()).toBe("/indexers");
    expect(within(dialog).getByLabelText("Tags")).toBeTruthy();

    fireEvent.click(within(dialog).getByRole("button", { name: "Back" }));
    answerDiscard("Discard");
    expect(await within(dialog).findByRole("button", { name: "Link Movies" })).toBeTruthy();
    // Back in the list nothing is unsaved, so the dialog closes without asking.
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(api.find("PUT", "/instances/1/indexers/1")).toHaveLength(0);
  });
});

describe("link removal", () => {
  it("removes a link only after a confirmation", async () => {
    const api = mockApi({
      "GET /indexers": { status: 200, body: [indexer({ links: [link()] })] },
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
      "DELETE /instances/{id}/indexers/{indexer_id}": { status: 204 },
    });
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Instances for NZBs" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(await within(dialog).findByRole("button", { name: "Edit Movies" }));
    fireEvent.click(await within(dialog).findByRole("button", { name: "Remove from Movies" }));
    const confirm = await screen.findByRole("alertdialog", { name: "Remove NZBs from Movies?" });
    expect(within(confirm).getByText(/predatarr stops asking it for Movies/)).toBeTruthy();
    expect(api.find("DELETE", "/instances/1/indexers/1")).toHaveLength(0);

    fireEvent.click(within(confirm).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(api.find("DELETE", "/instances/1/indexers/1")).toHaveLength(0);

    fireEvent.click(within(dialog).getByRole("button", { name: "Remove from Movies" }));
    const again = await screen.findByRole("alertdialog");
    fireEvent.click(within(again).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(api.find("DELETE", "/instances/1/indexers/1")).toHaveLength(1));
    // Focus goes back to the instance's row, not to the page behind the dialog.
    await waitFor(() =>
      expect(document.activeElement?.getAttribute("aria-label")).toMatch(/^(Link|Edit) Movies$/),
    );
  });
});

describe("index sync page", () => {
  const base = {
    "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
    "GET /indexers": {
      status: 200,
      body: [indexer({ links: [link({ arr_indexer_id: 12, last_synced_at: 100 })] })],
    },
    "GET /instances/{id}/proxy-key": {
      status: 200,
      body: { configured: true, rotated_at: 100, last_used_at: 200 },
    },
  };

  it("saves the level and the address, validating the address first", async () => {
    const api = mockApi({
      ...base,
      "GET /instances/{id}/indexer-sync": { status: 200, body: SYNC_OFF },
      "PUT /instances/{id}/indexer-sync": {
        status: 200,
        body: { ...SYNC_OFF, level: "full", proxy_url: "http://predatarr:9797" },
      },
    });
    renderPage(<SyncPage />);
    const form = await screen.findByRole("form", { name: "Sync settings for Movies" });
    expect(
      (screen.getByRole("button", { name: "Sync now for Movies" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    fireEvent.change(within(form).getByLabelText("Sync level"), { target: { value: "full" } });
    fireEvent.click(within(form).getByRole("button", { name: "Save settings" }));
    expect(await within(form).findByText(/Enter the address, for example/)).toBeTruthy();
    expect(api.find("PUT", "/instances/1/indexer-sync")).toHaveLength(0);
    fireEvent.change(within(form).getByLabelText(/Address of predatarr/), {
      target: { value: "http://predatarr:9797" },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Save settings" }));
    await waitFor(() => expect(api.find("PUT", "/instances/1/indexer-sync")).toHaveLength(1));
    expect(api.find("PUT", "/instances/1/indexer-sync")[0]?.body).toEqual({
      level: "full",
      drift_check_hours: 6,
      purge_before_hunt: true,
      proxy_url: "http://predatarr:9797",
    });
    expect(await screen.findByText("Entry #12")).toBeTruthy();
    expect(screen.getByText("Saved")).toBeTruthy();
    // The next edit is unsaved again.
    const saved = await screen.findByRole("form", { name: "Sync settings for Movies" });
    fireEvent.change(within(saved).getByLabelText(/Check for changes every/), {
      target: { value: "12" },
    });
    expect(screen.queryByText("Saved")).toBeNull();
  });

  it("previews the plan, syncs, and reports a failed entry", async () => {
    const api = mockApi({
      ...base,
      "GET /instances/{id}/indexer-sync": {
        status: 200,
        body: { ...SYNC_OFF, level: "add_remove", proxy_url: "http://predatarr:9797" },
      },
      "GET /instances/{id}/indexer-sync/preview": {
        status: 200,
        body: {
          level: "add_remove",
          in_sync: 1,
          unmanaged: ["ok (Prowlarr)"],
          actions: [
            {
              action: "create",
              name: "Usenet indexers (predatarr)",
              entry: "usenet",
              indexer_ids: [1],
              arr_id: null,
            },
            { action: "delete", name: "Old (predatarr)", entry: "", indexer_ids: [], arr_id: 4 },
          ],
        },
      },
      "POST /instances/{id}/indexer-sync": {
        status: 200,
        body: {
          created: 0,
          updated: 0,
          deleted: 1,
          failed: 1,
          entries: [
            {
              name: "Usenet indexers (predatarr)",
              action: "create",
              ok: false,
              error: "Query successful, but no results in the configured categories",
            },
            { name: "Old (predatarr)", action: "delete", ok: true, error: null },
            {
              name: "Older (predatarr)",
              action: "delete",
              ok: false,
              error: "kept_until_replaced",
            },
          ],
        },
      },
    });
    renderPage(<SyncPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Preview changes for Movies" }));
    const plan = await screen.findByRole("table", { name: "Planned changes" });
    expect(within(plan).getByText("Usenet indexers (predatarr)")).toBeTruthy();
    expect(within(plan).getByRole("columnheader", { name: "Entry" }).getAttribute("scope")).toBe(
      "col",
    );
    expect(within(plan).getByText("Remove")).toBeTruthy();
    expect(
      screen.getByText(/Not made by predatarr, so never touched: ok \(Prowlarr\)/),
    ).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Sync now for Movies" }));
    const result = await screen.findByText(/Added 0, updated 0, removed 1, 1 failed/);
    expect(result).toBeTruthy();
    expect(screen.getByText(/no results in the configured categories/)).toBeTruthy();
    expect(screen.getByText(/Kept until the shared entry is saved/)).toBeTruthy();
    expect(api.find("POST", "/instances/1/indexer-sync")[0]?.body).toEqual({
      confirm_deletes: false,
    });
  });

  const REMOVALS = {
    level: "full",
    in_sync: 0,
    unmanaged: [],
    actions: [{ action: "delete", name: "Old (predatarr)", entry: "", indexer_ids: [], arr_id: 4 }],
  };

  it("asks for a confirmation when a sync would remove most entries", async () => {
    let calls = 0;
    const api = mockApi({
      ...base,
      "GET /instances/{id}/indexer-sync": {
        status: 200,
        body: { ...SYNC_OFF, level: "full", proxy_url: "http://predatarr:9797" },
      },
      "GET /instances/{id}/indexer-sync/preview": { status: 200, body: REMOVALS },
      "POST /instances/{id}/indexer-sync": () => {
        calls += 1;
        return calls === 1
          ? { status: 409, body: apiError("sync_confirm_required", "x") }
          : {
              status: 200,
              body: { created: 0, updated: 0, deleted: 1205, failed: 0, entries: [] },
            };
      },
    });
    renderPage(<SyncPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Sync now for Movies" }));
    const confirm = await screen.findByRole("button", { name: "Remove these entries" });
    expect(screen.getByText(/would delete most of the entries/)).toBeTruthy();
    // What it removes is listed before the button, without a separate Preview.
    const plan = screen.getByRole("table", { name: "Planned changes" });
    expect(within(plan).getByText("Old (predatarr)")).toBeTruthy();
    expect(plan.compareDocumentPosition(confirm) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(api.find("GET", "/instances/1/indexer-sync/preview")).toHaveLength(1);
    fireEvent.click(confirm);
    expect(api.find("POST", "/instances/1/indexer-sync")).toHaveLength(1);
    fireEvent.click(
      within(await screen.findByRole("alertdialog")).getByRole("button", {
        name: "Confirm and remove",
      }),
    );
    expect(await screen.findByText(/removed 1,205/)).toBeTruthy();
    expect(api.find("POST", "/instances/1/indexer-sync").map((c) => c.body)).toEqual([
      { confirm_deletes: false },
      { confirm_deletes: true },
    ]);
  });

  it("offers no confirmation while the deletions it confirms cannot be shown", async () => {
    let previews = 0;
    mockApi({
      ...base,
      "GET /instances/{id}/indexer-sync": {
        status: 200,
        body: { ...SYNC_OFF, level: "full", proxy_url: "http://predatarr:9797" },
      },
      // The first preview answers; the one the refused sync asks for fails.
      "GET /instances/{id}/indexer-sync/preview": () =>
        ++previews === 1
          ? { status: 200, body: REMOVALS }
          : {
              status: 502,
              body: apiError("instance_unreachable", "Could not reach the instance."),
            },
      "POST /instances/{id}/indexer-sync": {
        status: 409,
        body: apiError("sync_confirm_required", "x"),
      },
    });
    renderPage(<SyncPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Preview changes for Movies" }));
    expect(await screen.findByRole("table", { name: "Planned changes" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Sync now for Movies" }));
    expect(await screen.findByText("Could not reach the instance.")).toBeTruthy();
    expect(previews).toBe(2);
    expect(screen.getByText(/would delete most of the entries/)).toBeTruthy();
    // The earlier plan is not what this sync would do: it goes, and nothing offers to confirm.
    expect(screen.queryByRole("table", { name: "Planned changes" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Remove these entries" })).toBeNull();
  });

  it("drops a plan or a sync answer that arrives after the settings are saved", async () => {
    let stored = { ...SYNC_OFF, level: "full", proxy_url: "http://predatarr:9797" };
    const api = mockApi({
      ...base,
      "GET /instances/{id}/indexer-sync": () => ({ status: 200, body: stored }),
      "PUT /instances/{id}/indexer-sync": (c) => {
        stored = { ...stored, ...(c.body as object) };
        return { status: 200, body: stored };
      },
      "GET /instances/{id}/indexer-sync/preview": { status: 200, body: REMOVALS },
      "POST /instances/{id}/indexer-sync": {
        status: 409,
        body: apiError("sync_confirm_required", "x"),
      },
    });
    // Radarr answers slowly: the preview and the sync wait until the test lets them through.
    const releasePlan = hold(api, "GET", "/instances/1/indexer-sync/preview");
    const releaseSync = hold(api, "POST", "/instances/1/indexer-sync");
    renderPage(<SyncPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Preview changes for Movies" }));
    const syncNow = screen.getByRole("button", { name: "Sync now for Movies" });
    fireEvent.click(syncNow);
    await waitFor(() => expect(syncNow.getAttribute("aria-busy")).toBe("true"));

    const form = screen.getByRole("form", { name: "Sync settings for Movies" });
    fireEvent.change(within(form).getByLabelText(/Check for changes every/), {
      target: { value: "12" },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Save settings" }));
    expect(await screen.findByText("Saved")).toBeTruthy();

    // Both answers are about the old settings: neither a plan nor a confirmation shows.
    releasePlan();
    releaseSync();
    await act(() => new Promise((r) => setTimeout(r, 50)));
    expect(screen.queryByRole("table", { name: "Planned changes" })).toBeNull();
    expect(screen.queryByText(/would delete most of the entries/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Remove these entries" })).toBeNull();
    expect(api.find("GET", "/instances/1/indexer-sync/preview")).toHaveLength(1);
  });

  it("drops an old plan, error and confirmation once the settings are saved", async () => {
    let stored = { ...SYNC_OFF, level: "full", proxy_url: "http://predatarr:9797" };
    mockApi({
      ...base,
      "GET /instances/{id}/indexer-sync": () => ({ status: 200, body: stored }),
      "PUT /instances/{id}/indexer-sync": (c) => {
        stored = { ...stored, ...(c.body as object) };
        return { status: 200, body: stored };
      },
      "GET /instances/{id}/indexer-sync/preview": { status: 200, body: REMOVALS },
      "POST /instances/{id}/indexer-sync": {
        status: 409,
        body: apiError("sync_confirm_required", "x"),
      },
    });
    renderPage(<SyncPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Sync now for Movies" }));
    expect(await screen.findByRole("button", { name: "Remove these entries" })).toBeTruthy();

    const form = screen.getByRole("form", { name: "Sync settings for Movies" });
    fireEvent.change(within(form).getByLabelText(/Check for changes every/), {
      target: { value: "12" },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Save settings" }));
    expect(await screen.findByText("Saved")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Remove these entries" })).toBeNull();
    expect(screen.queryByRole("table", { name: "Planned changes" })).toBeNull();
    expect(screen.queryByText(/would delete most of the entries/)).toBeNull();
  });

  it("asks before leaving the page with unsaved sync settings", async () => {
    mockApi({
      ...base,
      "GET /instances/{id}/indexer-sync": { status: 200, body: SYNC_OFF },
    });
    renderPage(<SyncPage />, { path: "/indexers/sync", route: "/indexers/sync" });
    const form = await screen.findByRole("form", { name: "Sync settings for Movies" });
    const card = screen.getByLabelText("Index sync for Movies");
    fireEvent.change(within(form).getByLabelText("Sync level"), { target: { value: "full" } });
    fireEvent.click(within(card).getByRole("link", { name: "Movies" }));
    fireEvent.click(await screen.findByRole("button", { name: "Stay" }));
    expect(currentLocation()).toBe("/indexers/sync");

    // Back to what is saved: nothing to lose, so the link just works.
    fireEvent.change(within(form).getByLabelText("Sync level"), { target: { value: "off" } });
    fireEvent.click(within(card).getByRole("link", { name: "Movies" }));
    await waitFor(() => expect(currentLocation()).toBe("/instances/1"));
    expect(screen.queryByRole("alertdialog", { name: /Leave without saving/ })).toBeNull();
  });

  it("says why a sync failed, with the request id", async () => {
    mockApi({
      ...base,
      "GET /instances/{id}/indexer-sync": {
        status: 200,
        body: { ...SYNC_OFF, level: "full", proxy_url: "http://predatarr:9797" },
      },
      "POST /instances/{id}/indexer-sync": {
        status: 502,
        body: apiError("instance_unreachable", "x", "req-42"),
      },
    });
    renderPage(<SyncPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Sync now for Movies" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Could not reach the instance.");
    expect(alert.textContent).toContain("Request ID: req-42");
  });

  it("waits for unsaved settings before previewing or syncing", async () => {
    let stored = { ...SYNC_OFF, proxy_url: "http://predatarr:9797" };
    const api = mockApi({
      ...base,
      "GET /instances/{id}/indexer-sync": () => ({ status: 200, body: stored }),
      "PUT /instances/{id}/indexer-sync": (c) => {
        stored = { ...stored, ...(c.body as object) };
        return { status: 200, body: stored };
      },
      "GET /instances/{id}/indexer-sync/preview": {
        status: 200,
        body: { level: "full", in_sync: 1, unmanaged: [], actions: [] },
      },
    });
    renderPage(<SyncPage />);
    const form = await screen.findByRole("form", { name: "Sync settings for Movies" });
    const button = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });
    const preview = () => button("Preview changes for Movies");
    const sync = () => button("Sync now for Movies");
    expect(sync().disabled).toBe(true);
    expect(screen.getByText("Choose a level other than Off to sync.")).toBeTruthy();

    // Full in the form, Off on the server: neither button may act on the old settings.
    fireEvent.change(within(form).getByLabelText("Sync level"), { target: { value: "full" } });
    expect(preview().disabled).toBe(true);
    expect(sync().disabled).toBe(true);
    expect(screen.getByText(/Save the settings first/)).toBeTruthy();
    expect(screen.queryByText("Choose a level other than Off to sync.")).toBeNull();

    // Back to what is saved: nothing is pending.
    fireEvent.change(within(form).getByLabelText("Sync level"), { target: { value: "off" } });
    expect(preview().disabled).toBe(false);
    expect(screen.queryByText(/Save the settings first/)).toBeNull();

    fireEvent.change(within(form).getByLabelText("Sync level"), { target: { value: "full" } });
    fireEvent.click(within(form).getByRole("button", { name: "Save settings" }));
    await waitFor(() => expect(sync().disabled).toBe(false));
    expect(preview().disabled).toBe(false);
    expect(screen.queryByText(/Save the settings first/)).toBeNull();
    fireEvent.click(preview());
    await waitFor(() =>
      expect(api.find("GET", "/instances/1/indexer-sync/preview")).toHaveLength(1),
    );
  });

  it("names every button after the label it shows", async () => {
    mockApi({
      ...base,
      "GET /instances/{id}/indexer-sync": {
        status: 200,
        body: { ...SYNC_OFF, level: "full", proxy_url: "http://predatarr:9797" },
      },
    });
    renderPage(<SyncPage />);
    const card = await screen.findByLabelText("Index sync for Movies");
    await within(card).findByRole("button", { name: "Rotate key of Movies" });
    await within(card).findByRole("button", { name: "Sync now for Movies" });
    expectLabelsInNames(card);
  });

  it("warns that a rotated key must be entered by hand unless the sync is Full", async () => {
    for (const [level, said] of [
      ["off", /Index sync is off, so enter the new key in Movies by hand/],
      ["add_remove", /does not update existing entries.*by hand/],
      ["full", /The next sync, in a few seconds, puts the new one into Movies/],
    ] as const) {
      mockApi({
        ...base,
        "GET /instances/{id}/indexer-sync": {
          status: 200,
          body: { ...SYNC_OFF, level, proxy_url: "http://predatarr:9797" },
        },
        "POST /instances/{id}/proxy-key/rotate": {
          status: 200,
          body: { proxy_key: "k".repeat(64), rotated_at: 300 },
        },
      });
      const view = renderPage(<SyncPage />);
      await screen.findByRole("form", { name: "Sync settings for Movies" });
      fireEvent.click(screen.getByRole("button", { name: "Rotate key of Movies" }));
      const confirm = await screen.findByRole("alertdialog", { name: "Rotate the key?" });
      expect(confirm.textContent).toMatch(said);
      fireEvent.click(within(confirm).getByRole("button", { name: "Rotate key" }));
      const shown = await screen.findByText("New key (shown once)");
      expect(shown.parentElement?.textContent).toMatch(level === "full" ? /next sync/ : /by hand/);
      view.unmount();
    }
  });

  it("offers to create the key, not to rotate it, while there is none", async () => {
    for (const [level, none, said, after] of [
      // At Off no sync runs to make the key.
      [
        "off",
        "No key yet. Create one below.",
        /Index sync is off, so enter it in Movies's predatarr entries by hand/,
        /by hand/,
      ],
      // Add and remove puts the key into the entries it makes; with no key yet there are none.
      [
        "add_remove",
        "No key yet. The next sync creates one.",
        /The next sync, in a few seconds, puts it into Movies/,
        /next sync/,
      ],
    ] as const) {
      let configured = false;
      const api = mockApi({
        ...base,
        "GET /instances/{id}/proxy-key": () => ({
          status: 200,
          body: configured
            ? { configured: true, rotated_at: 300, last_used_at: null }
            : { configured: false },
        }),
        "GET /instances/{id}/indexer-sync": {
          status: 200,
          body: { ...SYNC_OFF, level, proxy_url: "http://predatarr:9797" },
        },
        "POST /instances/{id}/proxy-key/rotate": () => {
          configured = true;
          return { status: 200, body: { proxy_key: "k".repeat(64), rotated_at: 300 } };
        },
      });
      const view = renderPage(<SyncPage />);
      const card = await screen.findByLabelText("Index sync for Movies");
      await screen.findByRole("form", { name: "Sync settings for Movies" });
      expect(await within(card).findByText(none)).toBeTruthy();
      expect(within(card).queryByRole("button", { name: /Rotate key/ })).toBeNull();
      expectLabelsInNames(card);
      fireEvent.click(within(card).getByRole("button", { name: "Create key for Movies" }));
      const confirm = await screen.findByRole("alertdialog", { name: "Create a key?" });
      expect(confirm.textContent).toMatch(said);
      expect(confirm.textContent).not.toMatch(/old key/);
      fireEvent.click(within(confirm).getByRole("button", { name: "Create key" }));
      const shown = await screen.findByText("New key (shown once)");
      // Now that a key exists the button rotates it; the shown key keeps the note of its making.
      await within(card).findByRole("button", { name: "Rotate key of Movies" });
      expect(shown.parentElement?.textContent).toMatch(after);
      // Only creates: the server keeps a key that exists by then.
      expect(api.find("POST", "/instances/1/proxy-key/rotate").map((c) => c.body)).toEqual([
        { create_only: true },
      ]);
      view.unmount();
    }
  });

  /** The key's state, without a key until `made()` says one exists. */
  const keyState = (made: () => boolean) => () => ({
    status: 200,
    body: made()
      ? { configured: true, rotated_at: 300, last_used_at: null }
      : { configured: false },
  });

  it("reloads the key's state after a sync, which makes a missing key", async () => {
    // A sync makes the key before it can stop to ask for a confirmation, so that one has too.
    for (const reply of [
      { status: 200, body: { created: 1, updated: 0, deleted: 0, failed: 0, entries: [] } },
      { status: 409, body: apiError("sync_confirm_required", "x") },
    ]) {
      let synced = false;
      mockApi({
        ...base,
        "GET /instances/{id}/proxy-key": keyState(() => synced),
        "GET /instances/{id}/indexer-sync": {
          status: 200,
          body: { ...SYNC_OFF, level: "full", proxy_url: "http://predatarr:9797" },
        },
        "GET /instances/{id}/indexer-sync/preview": { status: 200, body: REMOVALS },
        "POST /instances/{id}/indexer-sync": () => {
          synced = true;
          return reply;
        },
      });
      const view = renderPage(<SyncPage />);
      const card = await screen.findByLabelText("Index sync for Movies");
      await within(card).findByRole("button", { name: "Create key for Movies" });
      fireEvent.click(await within(card).findByRole("button", { name: "Sync now for Movies" }));
      expect(
        await within(card).findByRole("button", { name: "Rotate key of Movies" }),
      ).toBeTruthy();
      expect(within(card).getByText(/Key created/)).toBeTruthy();
      view.unmount();
    }
  });

  it("shows the key the sync a save queues makes, once that sync has run", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let stored = { ...SYNC_OFF, proxy_url: "http://predatarr:9797" };
    let made = false;
    const api = mockApi({
      ...base,
      "GET /instances/{id}/proxy-key": keyState(() => made),
      "GET /instances/{id}/indexer-sync": () => ({ status: 200, body: stored }),
      "PUT /instances/{id}/indexer-sync": (c) => {
        stored = { ...stored, ...(c.body as object) };
        // The save only queues the sync, which makes the key after its debounce (DEBOUNCE in
        // src/indexers/syncer.rs): the page's reload after the save comes first.
        setTimeout(() => (made = true), 5_000);
        return { status: 200, body: stored };
      },
    });
    const asked = () => api.find("GET", "/instances/1/proxy-key").length;
    renderPage(<SyncPage />);
    const card = await screen.findByLabelText("Index sync for Movies");
    await within(card).findByRole("button", { name: "Create key for Movies" });
    // At Off no sync makes the key, so nothing asks again.
    const atOff = asked();
    await act(() => vi.advanceTimersByTimeAsync(10_000));
    expect(asked()).toBe(atOff);

    const form = within(card).getByRole("form", { name: "Sync settings for Movies" });
    fireEvent.change(within(form).getByLabelText("Sync level"), { target: { value: "full" } });
    fireEvent.click(within(form).getByRole("button", { name: "Save settings" }));
    await waitFor(() => expect(asked()).toBeGreaterThan(atOff));
    await act(() => vi.advanceTimersByTimeAsync(100));
    // The reload answered before the sync ran: there is no key yet.
    expect(made).toBe(false);
    expect(within(card).getByText("No key yet. The next sync creates one.")).toBeTruthy();
    expect(within(card).getByRole("button", { name: "Create key for Movies" })).toBeTruthy();

    // The sync makes the key; the page asks again and shows it.
    await act(() => vi.advanceTimersByTimeAsync(7_000));
    expect(made).toBe(true);
    expect(await within(card).findByRole("button", { name: "Rotate key of Movies" })).toBeTruthy();
    expect(within(card).getByText(/Key created/)).toBeTruthy();
    expect(within(card).queryByText(/No key yet/)).toBeNull();

    // With the key there, it stops asking.
    const withKey = asked();
    await act(() => vi.advanceTimersByTimeAsync(10_000));
    expect(asked()).toBe(withKey);
  });

  it("asks for a key the next sync makes only while the tab is shown", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const api = mockApi({
      ...base,
      "GET /instances/{id}/proxy-key": { status: 200, body: { configured: false } },
      "GET /instances/{id}/indexer-sync": {
        status: 200,
        body: { ...SYNC_OFF, level: "add_remove", proxy_url: "http://predatarr:9797" },
      },
    });
    const asked = () => api.find("GET", "/instances/1/proxy-key").length;
    renderPage(<SyncPage />);
    const card = await screen.findByLabelText("Index sync for Movies");
    await within(card).findByText("No key yet. The next sync creates one.");
    try {
      focusManager.setFocused(false);
      const hidden = asked();
      await act(() => vi.advanceTimersByTimeAsync(10_000));
      expect(asked()).toBe(hidden);

      // Shown again: one reload for the focus, then one every few seconds.
      focusManager.setFocused(true);
      await act(() => vi.advanceTimersByTimeAsync(7_000));
      expect(asked()).toBeGreaterThanOrEqual(hidden + 3);
    } finally {
      focusManager.setFocused(undefined);
    }
  });

  it("checks for a key again before creating one, and warns when one was made", async () => {
    let made = false;
    const api = mockApi({
      ...base,
      "GET /instances/{id}/proxy-key": keyState(() => made),
      "GET /instances/{id}/indexer-sync": {
        status: 200,
        body: { ...SYNC_OFF, level: "add_remove", proxy_url: "http://predatarr:9797" },
      },
      "POST /instances/{id}/proxy-key/rotate": {
        status: 200,
        body: { proxy_key: "k".repeat(64), rotated_at: 400 },
      },
    });
    renderPage(<SyncPage />);
    const card = await screen.findByLabelText("Index sync for Movies");
    await within(card).findByRole("form", { name: "Sync settings for Movies" });
    fireEvent.click(await within(card).findByRole("button", { name: "Create key for Movies" }));
    const create = await screen.findByRole("alertdialog", { name: "Create a key?" });
    // A sync nobody watches (a changed indexer, the drift check) makes the key meanwhile.
    made = true;
    fireEvent.click(within(create).getByRole("button", { name: "Create key" }));

    // Not replaced on the strength of the old dialog: it now warns, and asks again.
    const confirm = await screen.findByRole("alertdialog", { name: "Rotate the key?" });
    expect(within(confirm).getByRole("alert").textContent).toMatch(/A key was made meanwhile/);
    expect(confirm.textContent).toMatch(/The old key stops working at once/);
    const rotate = within(confirm).getByRole("button", { name: "Rotate key" });
    expect(rotate.className).toMatch(/danger/);
    expect(api.find("POST", "/instances/1/proxy-key/rotate")).toHaveLength(0);

    fireEvent.click(rotate);
    const shown = await screen.findByText("New key (shown once)");
    // The note of a rotation: Add and remove does not put a new key into existing entries.
    expect(shown.parentElement?.textContent).toMatch(/does not update existing entries.*by hand/);
    expect(api.find("POST", "/instances/1/proxy-key/rotate")).toHaveLength(1);
  });

  it("keeps an open offer to create the key when a poll finds the one a sync made", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let made = false;
    const api = mockApi({
      ...base,
      "GET /instances/{id}/proxy-key": keyState(() => made),
      "GET /instances/{id}/indexer-sync": {
        status: 200,
        body: { ...SYNC_OFF, level: "add_remove", proxy_url: "http://predatarr:9797" },
      },
      "POST /instances/{id}/proxy-key/rotate": {
        status: 200,
        body: { proxy_key: "k".repeat(64), rotated_at: 400 },
      },
    });
    const asked = () => api.find("GET", "/instances/1/proxy-key").length;
    renderPage(<SyncPage />);
    const card = await screen.findByLabelText("Index sync for Movies");
    await within(card).findByRole("form", { name: "Sync settings for Movies" });
    fireEvent.click(await within(card).findByRole("button", { name: "Create key for Movies" }));
    const create = await screen.findByRole("alertdialog", { name: "Create a key?" });

    // The sync Add and remove runs makes the key while the dialog is open, and the poll finds it.
    made = true;
    const before = asked();
    await act(() => vi.advanceTimersByTimeAsync(3_500));
    expect(asked()).toBeGreaterThan(before);
    await within(card).findByText(/Key created/);

    // The open dialog still offers what it did: the same place must not now rotate the key the
    // sync just put into the instance, which Add and remove would never update there.
    expect(screen.getByRole("alertdialog", { name: "Create a key?" })).toBe(create);
    expect(create.textContent).not.toMatch(/old key/);
    const button = within(create).getByRole("button", { name: "Create key" });
    expect(button.className).not.toMatch(/danger/);
    fireEvent.click(button);

    // Its check reports the key, then the dialog warns and asks again.
    const confirm = await screen.findByRole("alertdialog", { name: "Rotate the key?" });
    expect(within(confirm).getByRole("alert").textContent).toMatch(/A key was made meanwhile/);
    expect(confirm.textContent).toMatch(/The old key stops working at once/);
    const rotate = within(confirm).getByRole("button", { name: "Rotate key" });
    expect(rotate.className).toMatch(/danger/);
    expect(api.find("POST", "/instances/1/proxy-key/rotate")).toHaveLength(0);

    fireEvent.click(rotate);
    const shown = await screen.findByText("New key (shown once)");
    expect(shown.parentElement?.textContent).toMatch(/does not update existing entries.*by hand/);
    expect(api.find("POST", "/instances/1/proxy-key/rotate")).toHaveLength(1);
  });

  it("warns the same way when the server finds a key made after the page's check", async () => {
    // The page's check still finds no key; a sync makes one just before the create arrives, and
    // the server keeps that one instead of replacing it.
    let made = false;
    const api = mockApi({
      ...base,
      "GET /instances/{id}/proxy-key": keyState(() => made),
      "GET /instances/{id}/indexer-sync": {
        status: 200,
        body: { ...SYNC_OFF, level: "add_remove", proxy_url: "http://predatarr:9797" },
      },
      "POST /instances/{id}/proxy-key/rotate": (call) => {
        if ((call.body as { create_only?: boolean } | undefined)?.create_only) {
          made = true;
          return { status: 409, body: apiError("key_exists", "This instance has a key already.") };
        }
        return { status: 200, body: { proxy_key: "k".repeat(64), rotated_at: 400 } };
      },
    });
    const posted = () => api.find("POST", "/instances/1/proxy-key/rotate").map((c) => c.body);
    renderPage(<SyncPage />);
    const card = await screen.findByLabelText("Index sync for Movies");
    await within(card).findByRole("form", { name: "Sync settings for Movies" });
    fireEvent.click(await within(card).findByRole("button", { name: "Create key for Movies" }));
    const create = await screen.findByRole("alertdialog", { name: "Create a key?" });
    fireEvent.click(within(create).getByRole("button", { name: "Create key" }));

    // The dialog says what the page's own check says, and asks again with the rotation's warning.
    const confirm = await screen.findByRole("alertdialog", { name: "Rotate the key?" });
    expect(within(confirm).getByRole("alert").textContent).toMatch(/A key was made meanwhile/);
    expect(confirm.textContent).toMatch(/The old key stops working at once/);
    const rotate = within(confirm).getByRole("button", { name: "Rotate key" });
    expect(rotate.className).toMatch(/danger/);
    expect(posted()).toEqual([{ create_only: true }]);
    expect(screen.queryByText("New key (shown once)")).toBeNull();
    // The card behind it now shows the key the sync made.
    expect(await within(card).findByText(/Key created/)).toBeTruthy();

    fireEvent.click(rotate);
    const shown = await screen.findByText("New key (shown once)");
    expect(shown.parentElement?.textContent).toMatch(/does not update existing entries.*by hand/);
    expect(posted()).toEqual([{ create_only: true }, { create_only: false }]);
  });

  it("claims no sync level for a rotated key while the settings are not there", async () => {
    mockApi({
      ...base,
      "GET /instances/{id}/indexer-sync": { status: 500, body: apiError("internal") },
      "POST /instances/{id}/proxy-key/rotate": {
        status: 200,
        body: { proxy_key: "k".repeat(64), rotated_at: 300 },
      },
    });
    renderPage(<SyncPage />);
    const card = await screen.findByLabelText("Index sync for Movies");
    expect(await within(card).findByText("Could not load this")).toBeTruthy();
    fireEvent.click(within(card).getByRole("button", { name: "Rotate key of Movies" }));
    const confirm = await screen.findByRole("alertdialog", { name: "Rotate the key?" });
    expect(confirm.textContent).not.toMatch(/at this level|is off/);
    expect(confirm.textContent).toMatch(
      /Unless index sync is Full, enter the new key in Movies by hand/,
    );
    fireEvent.click(within(confirm).getByRole("button", { name: "Rotate key" }));
    const shown = await screen.findByText("New key (shown once)");
    expect(shown.parentElement?.textContent).not.toMatch(/at this level|is off/);
    expect(shown.parentElement?.textContent).toMatch(/Unless index sync is Full/);
  });

  it("promises no sync for a missing key while the settings are not there", async () => {
    mockApi({
      ...base,
      "GET /instances/{id}/proxy-key": { status: 200, body: { configured: false } },
      "GET /instances/{id}/indexer-sync": { status: 500, body: apiError("internal") },
    });
    renderPage(<SyncPage />);
    const card = await screen.findByLabelText("Index sync for Movies");
    expect(await within(card).findByText("Could not load this")).toBeTruthy();
    expect(await within(card).findByText("No key yet. Create one below.")).toBeTruthy();
  });

  it("words a stored sync failure and keeps the *arr's own words", async () => {
    mockApi({
      ...base,
      "GET /indexers": {
        status: 200,
        body: [indexer({ id: 1, links: [link({ last_sync_error: "arr_schema_missing" })] })],
      },
      "GET /instances/{id}/indexer-sync": { status: 200, body: SYNC_OFF },
    });
    const page = renderPage(<SyncPage />);
    expect(await screen.findByText(/offers no Newznab or Torznab/)).toBeTruthy();
    page.unmount();

    mockApi({
      ...base,
      "GET /indexers": {
        status: 200,
        body: [indexer({ id: 1, links: [link({ last_sync_error: "instance_auth_failed" })] })],
      },
      "GET /instances/{id}/indexer-sync": { status: 200, body: SYNC_OFF },
    });
    const next = renderPage(<SyncPage />);
    expect(await screen.findByText("The instance rejected the API key.")).toBeTruthy();
    next.unmount();

    mockApi({
      ...base,
      "GET /indexers": {
        status: 200,
        body: [indexer({ id: 1, links: [link({ last_sync_error: "Query successful" })] })],
      },
      "GET /instances/{id}/indexer-sync": { status: 200, body: SYNC_OFF },
    });
    renderPage(<SyncPage />);
    expect(await screen.findByText("Query successful")).toBeTruthy();
  });

  it("shows a rotated proxy key once and never loads it again", async () => {
    const api = mockApi({
      ...base,
      "GET /instances/{id}/indexer-sync": { status: 200, body: SYNC_OFF },
      "POST /instances/{id}/proxy-key/rotate": {
        status: 200,
        body: { proxy_key: "k".repeat(64), rotated_at: 300 },
      },
    });
    renderPage(<SyncPage />);
    const created = await screen.findByText(/Key created .*last used/);
    // Each relative time also gives the exact one.
    expect([...created.querySelectorAll("time")].map((t) => t.dateTime)).toEqual([
      new Date(100_000).toISOString(),
      new Date(200_000).toISOString(),
    ]);
    const linked = screen.getByRole("table", { name: "Indexers linked to Movies" });
    expect(within(linked).getAllByRole("cell")[2]?.querySelector("time")?.dateTime).toBe(
      new Date(100_000).toISOString(),
    );
    expect(document.body.textContent).not.toContain("k".repeat(64));
    fireEvent.click(screen.getByRole("button", { name: "Rotate key of Movies" }));
    fireEvent.click(await screen.findByRole("button", { name: "Rotate key" }));
    expect(await screen.findByText("k".repeat(64))).toBeTruthy();
    expect(api.find("POST", "/instances/1/proxy-key/rotate")).toHaveLength(1);
  });

  it("forgets a rotated key once the page is left", async () => {
    mockApi({
      ...base,
      "GET /instances/{id}/indexer-sync": { status: 200, body: SYNC_OFF },
      "POST /instances/{id}/proxy-key/rotate": {
        status: 200,
        body: { proxy_key: "k".repeat(64), rotated_at: 300 },
      },
    });
    const qc = makeQueryClient();
    qc.setDefaultOptions({ queries: { retry: false, staleTime: 0, gcTime: Infinity } });
    const view = render(
      <QueryClientProvider client={qc}>
        <MemoryRouter>
          <SyncPage />
        </MemoryRouter>
      </QueryClientProvider>,
    );
    const held = () =>
      qc
        .getMutationCache()
        .getAll()
        .some((m) => JSON.stringify(m.state.data ?? null).includes("k".repeat(64)));
    fireEvent.click(await screen.findByRole("button", { name: "Rotate key of Movies" }));
    fireEvent.click(await screen.findByRole("button", { name: "Rotate key" }));
    expect(await screen.findByText("k".repeat(64))).toBeTruthy();
    expect(held()).toBe(true);
    view.unmount();
    // A second after the page lets go of it, not TanStack's default five minutes.
    await waitFor(() => expect(held()).toBe(false));
  });
});

describe("cache page", () => {
  it("shows the cache and empties a selection", async () => {
    const api = mockApi({
      "GET /cache": {
        status: 200,
        body: { entries: 12, bytes: 2048, max_bytes: 1073741824, hits: 40 },
      },
      "GET /indexers": {
        status: 200,
        body: [indexer(), indexer({ id: 2, name: "Tracker", state: "degraded" })],
      },
      "POST /cache/purge": { status: 200, body: { removed: 1234 } },
    });
    renderPage(<CachePage />);
    const stats = await screen.findByLabelText("Cache size");
    expect(within(stats).getByText("12")).toBeTruthy();
    expect(within(stats).getByText("40")).toBeTruthy();
    expect(within(stats).getByText("of 1.0 GB allowed")).toBeTruthy();
    expect(await screen.findByText("Backing off")).toBeTruthy();
    expect(screen.getAllByText(/Today: 0 searches · 0 downloads/).length).toBe(2);

    fireEvent.change(screen.getByLabelText("Indexer"), { target: { value: "2" } });
    fireEvent.change(screen.getByLabelText("Kind"), { target: { value: "search" } });
    fireEvent.click(screen.getByRole("button", { name: "Empty selection" }));
    fireEvent.click(await screen.findByRole("button", { name: "Empty" }));
    expect(await screen.findByText("Removed 1,234")).toBeTruthy();
    expect(api.find("POST", "/cache/purge")[0]?.body).toEqual({ indexer_id: 2, kind: "search" });
  });

  it("sets the maximum age of cached answers", async () => {
    const api = mockApi({
      "GET /cache": {
        status: 200,
        body: { entries: 12, bytes: 2048, max_bytes: 1073741824, hits: 40, max_age_minutes: null },
      },
      "GET /indexers": { status: 200, body: [] },
      "PUT /cache/settings": { status: 200, body: { max_age_minutes: 360, removed: 5 } },
    });
    renderPage(<CachePage />);
    const age = (await screen.findByLabelText(
      "Delete cached answers older than",
    )) as HTMLSelectElement;
    expect(age.value).toBe("");
    fireEvent.change(age, { target: { value: "360" } });
    expect(age.selectedOptions[0]?.textContent).toBe("6 h");
    fireEvent.click(screen.getByRole("button", { name: "Save maximum age" }));
    expect(await screen.findByText("Saved · removed 5")).toBeTruthy();
    expect(api.find("PUT", "/cache/settings")[0]?.body).toEqual({ max_age_minutes: 360 });
  });

  it("shows a maximum age the list does not offer", async () => {
    mockApi({
      "GET /cache": {
        status: 200,
        body: { entries: 0, bytes: 0, max_bytes: 1, hits: 0, max_age_minutes: 90 },
      },
      "GET /indexers": { status: 200, body: [] },
    });
    renderPage(<CachePage />);
    const age = (await screen.findByLabelText(
      "Delete cached answers older than",
    )) as HTMLSelectElement;
    expect(age.selectedOptions[0]?.textContent).toBe("1 h 30 min");
  });

  it("names the scope before emptying, and announces what went", async () => {
    const api = mockApi({
      "GET /cache": {
        status: 200,
        body: { entries: 12, bytes: 2048, max_bytes: 1073741824, hits: 40 },
      },
      "GET /indexers": {
        status: 200,
        body: [indexer(), indexer({ id: 2, name: "Tracker" })],
      },
      "POST /cache/purge": { status: 200, body: { removed: 3 } },
    });
    renderPage(<CachePage />);
    await screen.findByLabelText("Cache size");
    await screen.findByRole("option", { name: "Tracker" });
    // Nothing chosen empties everything, and the confirmation says so.
    fireEvent.click(screen.getByRole("button", { name: "Empty selection" }));
    let confirm = await screen.findByRole("alertdialog", { name: "Empty every cached answer?" });
    expect(confirm.textContent).toContain("12 cached answers are removed.");
    fireEvent.click(within(confirm).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());

    fireEvent.change(screen.getByLabelText("Indexer"), { target: { value: "2" } });
    fireEvent.change(screen.getByLabelText("Kind"), { target: { value: "rss" } });
    fireEvent.click(screen.getByRole("button", { name: "Empty selection" }));
    confirm = await screen.findByRole("alertdialog", { name: "Empty Tracker's cached RSS polls?" });
    fireEvent.click(within(confirm).getByRole("button", { name: "Empty" }));
    const removed = await screen.findByText("Removed 3");
    expect(removed.closest("[role=status]")).toBeTruthy();
    expect(api.find("POST", "/cache/purge")[0]?.body).toEqual({ indexer_id: 2, kind: "rss" });

    // A new selection is not what was emptied.
    fireEvent.change(screen.getByLabelText("Kind"), { target: { value: "" } });
    expect(screen.queryByText("Removed 3")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Empty selection" }));
    expect(
      await screen.findByRole("alertdialog", { name: "Empty Tracker's cached answers?" }),
    ).toBeTruthy();
  });

  it("words an indexer's health as the indexer list does", async () => {
    mockApi({
      "GET /cache": { status: 200, body: { entries: 0, bytes: 0, max_bytes: 1, hits: 0 } },
      "GET /indexers": {
        status: 200,
        body: [
          indexer({ id: 3, name: "Idle", enabled: false }),
          indexer({
            id: 4,
            name: "Refused",
            state: "disabled",
            last_error: "indexer_auth_failed",
          }),
        ],
      },
    });
    renderPage(<CachePage />);
    const health = await screen.findByRole("region", { name: "Indexer health" });
    const row = (name: string) => within(health).getByText(name).closest("li") as HTMLElement;
    await within(health).findByText("Idle");
    // Switched off keeps its "ok" state; it must not read as working.
    expect(within(row("Idle")).getByText("Off")).toBeTruthy();
    expect(within(row("Idle")).queryByText("Working")).toBeNull();
    expect(within(row("Refused")).getByText("Key refused")).toBeTruthy();
    expect(within(row("Refused")).getByText(/refused the API key/)).toBeTruthy();
  });
});

describe("instance page card", () => {
  it("only summarises the indexers and points to their pages", async () => {
    mockApi({
      "GET /instances/{id}/indexers": {
        status: 200,
        body: [link({ arr_indexer_id: 4 }), link({ indexer_id: 2, enabled: false })],
      },
      "GET /instances/{id}/indexer-sync": {
        status: 200,
        body: { ...SYNC_OFF, level: "add_remove", proxy_url: "http://predatarr:9797" },
      },
    });
    renderPage(<IndexersCard inst={instance({ id: 1, name: "Movies" })} />);
    expect(await screen.findByText(/1 indexer linked, 1 in Radarr/)).toBeTruthy();
    expect(screen.getByText("Add and remove")).toBeTruthy();
    expect(screen.getByRole("link", { name: "Manage indexers" }).getAttribute("href")).toBe(
      "/indexers",
    );
    expect(screen.getByRole("link", { name: "Index sync" }).getAttribute("href")).toBe(
      "/indexers/sync",
    );
    expect(screen.queryByRole("button")).toBeNull();
  });
});

const PROXY = {
  id: 3,
  name: "VPN gateway",
  scheme: "socks5h",
  host: "proxy.lan",
  port: 1080,
  has_password: true,
  created_at: 1,
  updated_at: 1,
  indexers: 0,
  usenet: false,
  notify_channels: 0,
  download_clients: 0,
};

describe("limits, proxy and tags", () => {
  it("shows what was spent today", async () => {
    mockApi({
      "GET /indexers": {
        status: 200,
        body: [
          indexer({
            queries_per_day: 100,
            queries_today: 12,
            grabs_per_day: 20,
            grabs_today: 3,
            proxy_id: 3,
          }),
        ],
      },
    });
    renderPage(<IndexersPage />);
    expect(
      await screen.findByText(/Today: 12 of 100 searches · 3 of 20 downloads · through a proxy/),
    ).toBeTruthy();
  });

  it("groups the digits of large counts", async () => {
    mockApi({
      "GET /indexers": {
        status: 200,
        body: [indexer({ queries_per_day: 20_000, queries_today: 12_345, grabs_today: 1_500 })],
      },
      "GET /cache": { status: 200, body: { entries: 1, bytes: 1, max_bytes: 2, hits: 0 } },
    });
    const view = renderPage(<IndexersPage />);
    expect(
      await screen.findByText(/Today: 12,345 of 20,000 searches · 1,500 downloads/),
    ).toBeTruthy();
    view.unmount();
    renderPage(<CachePage />);
    // The cache page words the day's usage like the indexer list.
    expect(
      await screen.findByText(/Today: 12,345 of 20,000 searches · 1,500 downloads/),
    ).toBeTruthy();
  });

  it("sends the limits and the proxy, and checks them first", async () => {
    const api = mockApi({
      "GET /proxies": { status: 200, body: [PROXY] },
      "POST /indexers": { status: 201, body: indexer() },
      "GET /indexers": { status: 200, body: [] },
    });
    renderPage(<IndexerForm indexer={null} open onOpenChange={() => {}} />);
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "NZBs" } });
    fireEvent.change(screen.getByLabelText("Indexer address"), {
      target: { value: "https://nzbs.example.com" },
    });
    fireEvent.change(screen.getByLabelText("Indexer API key"), { target: { value: KEY } });
    fireEvent.change(screen.getByLabelText("Searches per day"), { target: { value: "0" } });
    fireEvent.change(screen.getByLabelText("Requests at once"), { target: { value: "11" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findAllByText(/A whole number from 1 to 1,000,000/)).toHaveLength(1);
    expect(screen.getByText("A whole number from 1 to 10.")).toBeTruthy();
    expect(api.find("POST", "/indexers")).toHaveLength(0);

    fireEvent.change(screen.getByLabelText("Searches per day"), { target: { value: "100" } });
    fireEvent.change(screen.getByLabelText("Downloads per day"), { target: { value: "20" } });
    fireEvent.change(screen.getByLabelText("Minimum time between requests (ms)"), {
      target: { value: "500" },
    });
    fireEvent.change(screen.getByLabelText("Requests at once"), { target: { value: "3" } });
    fireEvent.click(await screen.findByRole("radio", { name: /VPN gateway/ }));
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("POST", "/indexers")).toHaveLength(1));
    expect(api.find("POST", "/indexers")[0]?.body).toMatchObject({
      queries_per_day: 100,
      grabs_per_day: 20,
      min_interval_ms: 500,
      max_concurrent: 3,
      proxy_id: 3,
    });
  });

  it("keeps a stored proxy until another choice, offered as a list", async () => {
    const api = mockApi({
      "GET /proxies": { status: 200, body: [PROXY] },
      "PUT /indexers/{id}": { status: 200, body: indexer() },
      "GET /indexers": { status: 200, body: [] },
    });
    renderPage(<IndexerForm indexer={indexer({ proxy_id: 3 })} open onOpenChange={() => {}} />);
    const saved = await screen.findByRole<HTMLInputElement>("radio", { name: /VPN gateway/ });
    expect(saved.checked).toBe(true);
    expect(screen.queryByRole("combobox", { name: /proxy/i })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/indexers/1")).toHaveLength(1));
    // Only a change is sent: the server starts a changed connection over, caps and cache gone.
    expect(api.find("PUT", "/indexers/1")[0]?.body).not.toHaveProperty("proxy_id");
    fireEvent.click(screen.getByRole("radio", { name: "Direct" }));
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/indexers/1")).toHaveLength(2));
    expect(api.find("PUT", "/indexers/1")[1]?.body).toMatchObject({ proxy_id: null });
  });

  it("leaves the proxy out when an edit does not change it", async () => {
    const api = mockApi({
      "PUT /indexers/{id}": { status: 200, body: indexer() },
      "GET /indexers": { status: 200, body: [] },
    });
    renderPage(<IndexerForm indexer={indexer()} open onOpenChange={() => {}} />);
    fireEvent.change(screen.getByLabelText("Priority"), { target: { value: "9" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/indexers/1")).toHaveLength(1));
    const sent = api.find("PUT", "/indexers/1")[0]?.body;
    expect(sent).toMatchObject({ priority: 9 });
    expect(sent).not.toHaveProperty("proxy_id");
  });

  it("takes a proxy on an https indexer without the key", async () => {
    const api = mockApi({
      "GET /proxies": { status: 200, body: [PROXY] },
      "POST /indexers/test": { status: 200, body: { ok: true } },
      "PUT /indexers/{id}": { status: 200, body: indexer() },
      "GET /indexers": { status: 200, body: [] },
    });
    const secure = indexer({ base_url: "https://indexer.example.com/", allow_http: false });
    renderPage(<IndexerForm indexer={secure} open onOpenChange={() => {}} />);
    fireEvent.click(await screen.findByRole("radio", { name: /VPN gateway/ }));
    fireEvent.click(screen.getByRole("button", { name: "Test indexer" }));
    await waitFor(() => expect(api.find("POST", "/indexers/test")).toHaveLength(1));
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/indexers/1")).toHaveLength(1));
    const sent = api.find("PUT", "/indexers/1")[0]?.body;
    expect(sent).toMatchObject({ proxy_id: 3 });
    expect(sent).not.toHaveProperty("api_key");
  });

  it("asks for the key when plain HTTP is allowed under a proxy", async () => {
    const api = mockApi({
      "GET /proxies": { status: 200, body: [PROXY] },
      "GET /indexers": { status: 200, body: [] },
    });
    const secure = indexer({
      base_url: "https://indexer.example.com/",
      allow_http: false,
      proxy_id: 3,
    });
    renderPage(<IndexerForm indexer={secure} open onOpenChange={() => {}} />);
    fireEvent.click(await screen.findByRole("checkbox", { name: /Allow plain HTTP/ }));
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(
      await screen.findByText("A proxy can read the key over plain HTTP, so enter it again."),
    ).toBeTruthy();
    expect(api.find("PUT", "/indexers/1")).toHaveLength(0);
  });

  it("asks for the key again when a plain-http indexer moves to another proxy, not to Direct", async () => {
    const api = mockApi({
      "GET /proxies": { status: 200, body: [PROXY] },
      "POST /indexers/test": { status: 200, body: { ok: true } },
      "PUT /indexers/{id}": { status: 200, body: indexer() },
      "GET /indexers": { status: 200, body: [] },
    });
    const plain = indexer({ base_url: "http://indexer.local/", allow_http: true });
    renderPage(<IndexerForm indexer={plain} open onOpenChange={() => {}} />);
    fireEvent.click(await screen.findByRole("radio", { name: /VPN gateway/ }));
    fireEvent.click(screen.getByRole("button", { name: "Test indexer" }));
    const why = "A proxy can read the key over plain HTTP, so enter it again.";
    expect(await screen.findByText(why)).toBeTruthy();
    expect(screen.getByLabelText("Indexer API key").getAttribute("aria-invalid")).toBe("true");
    expect(api.find("POST", "/indexers/test")).toHaveLength(0);
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(api.find("PUT", "/indexers/1")).toHaveLength(0);

    fireEvent.change(screen.getByLabelText("Indexer API key"), { target: { value: KEY } });
    expect(screen.queryByText(why)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/indexers/1")).toHaveLength(1));
    expect(api.find("PUT", "/indexers/1")[0]?.body).toMatchObject({ proxy_id: 3, api_key: KEY });
  });

  it("takes a proxy away without the key", async () => {
    const api = mockApi({
      "GET /proxies": { status: 200, body: [PROXY] },
      "PUT /indexers/{id}": { status: 200, body: indexer() },
      "GET /indexers": { status: 200, body: [] },
    });
    renderPage(<IndexerForm indexer={indexer({ proxy_id: 3 })} open onOpenChange={() => {}} />);
    fireEvent.click(await screen.findByRole("radio", { name: "Direct" }));
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/indexers/1")).toHaveLength(1));
    expect(api.find("PUT", "/indexers/1")[0]?.body).toMatchObject({ proxy_id: null });
  });

  it("points to Settings while no proxy is saved", async () => {
    mockApi({
      "GET /proxies": { status: 200, body: [] },
      "GET /indexers": { status: 200, body: [] },
    });
    renderPage(<IndexerForm indexer={null} open onOpenChange={() => {}} />);
    expect(await screen.findByRole("link", { name: "Add one in Settings" })).toBeTruthy();
  });

  it("sends the indexer's own cache age, empty for the usual, and checks its range", async () => {
    const api = mockApi({
      "PUT /indexers/{id}": { status: 200, body: indexer() },
      "GET /indexers": { status: 200, body: [] },
    });
    renderPage(
      <IndexerForm indexer={indexer({ cache_max_age_minutes: 90 })} open onOpenChange={() => {}} />,
    );
    const field = screen.getByLabelText("Cache lifetime (minutes)") as HTMLInputElement;
    expect(field.value).toBe("90");
    for (const bad of ["0", "43201", "7.5", "x"]) {
      fireEvent.change(field, { target: { value: bad } });
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      expect(
        await screen.findByText("A whole number from 1 to 43,200, or empty for the usual."),
      ).toBeTruthy();
    }
    expect(api.find("PUT", "/indexers/1")).toHaveLength(0);
    fireEvent.change(field, { target: { value: "15" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/indexers/1")).toHaveLength(1));
    expect(api.find("PUT", "/indexers/1")[0]?.body).toMatchObject({ cache_max_age_minutes: 15 });
    fireEvent.change(field, { target: { value: "" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/indexers/1")).toHaveLength(2));
    expect(api.find("PUT", "/indexers/1")[1]?.body).toMatchObject({ cache_max_age_minutes: null });
  });

  it("sends the RSS prefetch interval, empty for off, and checks its range", async () => {
    const api = mockApi({
      "PUT /indexers/{id}": { status: 200, body: indexer() },
      "GET /indexers": { status: 200, body: [] },
    });
    renderPage(
      <IndexerForm indexer={indexer({ rss_prefetch_minutes: 30 })} open onOpenChange={() => {}} />,
    );
    const field = screen.getByLabelText("Fetch RSS every (minutes)") as HTMLInputElement;
    expect(field.value).toBe("30");
    for (const bad of ["4", "121", "7.5", "x"]) {
      fireEvent.change(field, { target: { value: bad } });
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      expect(
        await screen.findByText("A whole number from 5 to 120, or empty for off."),
      ).toBeTruthy();
    }
    expect(api.find("PUT", "/indexers/1")).toHaveLength(0);
    fireEvent.change(field, { target: { value: "15" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/indexers/1")).toHaveLength(1));
    expect(api.find("PUT", "/indexers/1")[0]?.body).toMatchObject({ rss_prefetch_minutes: 15 });
    fireEvent.change(field, { target: { value: "" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/indexers/1")).toHaveLength(2));
    // Sent as null, so a stored interval is switched off rather than kept.
    expect(api.find("PUT", "/indexers/1")[1]?.body).toMatchObject({ rss_prefetch_minutes: null });
  });

  it("marks an indexer that ignores ids, and says so on the list", async () => {
    const api = mockApi({
      "PUT /indexers/{id}": { status: 200, body: indexer() },
      "GET /indexers": { status: 200, body: [] },
    });
    const { unmount } = renderPage(
      <IndexerForm indexer={indexer()} open onOpenChange={() => {}} />,
    );
    const box = screen.getByLabelText("Search by title, not by ids") as HTMLInputElement;
    expect(box.checked).toBe(false);
    fireEvent.click(box);
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/indexers/1")).toHaveLength(1));
    expect(api.find("PUT", "/indexers/1")[0]?.body).toMatchObject({ ignores_ids: true });
    unmount();

    mockApi({ "GET /indexers": { status: 200, body: [indexer({ ignores_ids: true })] } });
    renderPage(<IndexersPage />);
    expect(await screen.findByText("Searched by title: it ignores ids")).toBeTruthy();
  });

  it("names itself Sonarr only when switched on, in a test too, and says so on the list", async () => {
    const api = mockApi({
      "PUT /indexers/{id}": { status: 200, body: indexer() },
      "POST /indexers/test": { status: 200, body: { ok: true, caps: null } },
      "GET /indexers": { status: 200, body: [] },
    });
    const { unmount } = renderPage(
      <IndexerForm indexer={indexer()} open onOpenChange={() => {}} />,
    );
    const box = screen.getByLabelText("Identify as Sonarr") as HTMLInputElement;
    expect(box.checked).toBe(false);
    fireEvent.click(box);
    fireEvent.click(screen.getByRole("button", { name: "Test indexer" }));
    await waitFor(() => expect(api.find("POST", "/indexers/test")).toHaveLength(1));
    expect(api.find("POST", "/indexers/test")[0]?.body).toMatchObject({ identify_as_sonarr: true });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/indexers/1")).toHaveLength(1));
    expect(api.find("PUT", "/indexers/1")[0]?.body).toMatchObject({ identify_as_sonarr: true });
    unmount();

    mockApi({ "GET /indexers": { status: 200, body: [indexer({ identify_as_sonarr: true })] } });
    renderPage(<IndexersPage />);
    expect(await screen.findByText("Identifies as Sonarr")).toBeTruthy();
  });

  it("saves what MULTi means there, never the original alone, and says it on the list", async () => {
    const langs = { status: 200, body: [{ code: "fra", name: "French" }] };
    const api = mockApi({
      "PUT /indexers/{id}": { status: 200, body: indexer() },
      "GET /indexers": { status: 200, body: [] },
      "GET /languages": langs,
    });
    const { unmount } = renderPage(
      <IndexerForm indexer={indexer()} open onOpenChange={() => {}} />,
    );
    const box = screen.getByRole("combobox", { name: "MULTi means" });
    fireEvent.click(box);
    fireEvent.click(await screen.findByRole("option", { name: "Original language" }));
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(screen.getByText("Add the language that comes with the original.")).toBeTruthy();
    expect(api.find("PUT", "/indexers/1")).toHaveLength(0);
    fireEvent.click(box);
    fireEvent.click(await screen.findByRole("option", { name: /French/ }));
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/indexers/1")).toHaveLength(1));
    expect(api.find("PUT", "/indexers/1")[0]?.body).toMatchObject({
      multi_languages: ["$original", "fra"],
    });
    unmount();

    mockApi({
      "GET /indexers": {
        status: 200,
        body: [indexer({ multi_languages: ["$original", "fra"] })],
      },
      "GET /languages": langs,
    });
    renderPage(<IndexersPage />);
    expect(await screen.findByText("MULTi means Original language, French")).toBeTruthy();
  });

  it("says on the list how often an indexer's RSS is prefetched", async () => {
    mockApi({
      "GET /indexers": {
        status: 200,
        body: [
          indexer({ rss_prefetch_minutes: 15, rss_feeds: 2 }),
          indexer({ id: 2, name: "Quiet", rss_prefetch_minutes: 60, rss_feeds: 0 }),
          indexer({ id: 3, name: "Off" }),
        ],
      },
      "GET /instances": { status: 200, body: [] },
    });
    renderPage(<IndexersPage />);
    expect(await screen.findByText("RSS fetched every 15 min · 2 feeds polled")).toBeTruthy();
    expect(screen.getByText("RSS fetched every 60 min · no instance polls it yet")).toBeTruthy();
    expect(screen.getAllByText(/RSS fetched every/)).toHaveLength(2);
    expect(screen.getByRole("link", { name: "Request log" }).getAttribute("href")).toBe(
      "/indexers/requests",
    );
  });

  it("sends link tags and refuses bad ones", async () => {
    const api = mockApi({
      "GET /indexers": { status: 200, body: [indexer()] },
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
      "PUT /instances/{id}/indexers/{indexer_id}": { status: 200, body: link() },
    });
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Instances for NZBs" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(await within(dialog).findByRole("button", { name: "Link Movies" }));
    fireEvent.change(await within(dialog).findByLabelText("Tags"), {
      target: { value: "Bad Tag" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByText(/Up to 10 tags of lowercase/)).toBeTruthy();
    expect(api.find("PUT", "/instances/1/indexers/1")).toHaveLength(0);
    fireEvent.change(within(dialog).getByLabelText("Tags"), { target: { value: "usenet, fast" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/instances/1/indexers/1")).toHaveLength(1));
    expect(api.find("PUT", "/instances/1/indexers/1")[0]?.body).toMatchObject({
      tags: ["usenet", "fast"],
    });
  });
});

describe("prowlarr import page", () => {
  const inventory = {
    portable: 2,
    blocked: 2,
    items: [
      {
        name: "NZBdemo",
        implementation: "Newznab",
        protocol: "usenet",
        portable: true,
        reason: null,
        base_url: "https://api.nzbdemo.test",
        api_path: "/api",
        enabled: true,
        already_added: false,
      },
      {
        name: "NZBs",
        implementation: "Newznab",
        protocol: "usenet",
        portable: true,
        reason: null,
        base_url: "https://nzbs.example.com",
        api_path: "/api",
        enabled: true,
        already_added: true,
      },
      {
        name: "BTN",
        implementation: "BroadcastheNet",
        protocol: "torrent",
        portable: false,
        reason: "native",
        base_url: null,
        api_path: null,
        enabled: false,
        already_added: false,
      },
      {
        name: "Some Tracker",
        implementation: "Cardigann",
        protocol: "torrent",
        portable: false,
        reason: "cardigann",
        base_url: null,
        api_path: null,
        enabled: true,
        already_added: false,
      },
    ],
  };

  it("validates, lists what can move and prefills the form without the key", async () => {
    const api = mockApi({
      "GET /indexers": { status: 200, body: [] },
      "POST /prowlarr/inventory": { status: 200, body: inventory },
    });
    renderPage(<ImportPage />);
    fireEvent.click(screen.getByRole("button", { name: "List Prowlarr's indexers" }));
    expect(await screen.findByText(/Enter Prowlarr's address/)).toBeTruthy();
    expect(api.find("POST", "/prowlarr/inventory")).toHaveLength(0);
    fireEvent.change(screen.getByLabelText("Prowlarr address"), {
      target: { value: "http://prowlarr:9696" },
    });
    fireEvent.change(screen.getByLabelText("Prowlarr API key"), {
      target: { value: "PROWLARR-KEY" },
    });
    fireEvent.click(screen.getByLabelText("Allow plain HTTP"));
    fireEvent.click(screen.getByRole("button", { name: "List Prowlarr's indexers" }));

    expect(await screen.findByText(/2 of 4 can move to predatarr\. 2 cannot/)).toBeTruthy();
    expect(api.find("POST", "/prowlarr/inventory")[0]?.body).toEqual({
      url: "http://prowlarr:9696",
      api_key: "PROWLARR-KEY",
      allow_http: true,
    });
    expect(
      screen.getByLabelText<HTMLInputElement>("Prowlarr API key").value,
      "the key field is cleared",
    ).toBe("");
    // Cleared by a listing that worked, it is no mistake to point out.
    expect(screen.queryByText(/Enter Prowlarr's API key/)).toBeNull();
    // Each card has a visible heading that names it.
    expect(screen.getByRole("heading", { name: "Connect to Prowlarr" })).toBeTruthy();
    expect(screen.getByRole("region", { name: "Prowlarr's indexers" })).toBeTruthy();
    const table = screen.getByRole("table", { name: "Indexers in Prowlarr" });
    // Four columns of chips and buttons scroll inside their own box on a phone.
    expect(table.parentElement?.classList.contains(ui.tableWrap as string)).toBe(true);
    expect(
      within(table)
        .getAllByRole("columnheader")
        .map((h) => h.getAttribute("scope")),
    ).toEqual(["col", "col", "col", "col"]);
    expect(within(table).getByText(/predatarr cannot reach it/)).toBeTruthy();
    expect(within(table).getByText(/scrapes this site/)).toBeTruthy();
    expect(within(table).getByText("Already added")).toBeTruthy();
    expect(within(table).queryByRole("button", { name: "Add BTN" })).toBeNull();

    fireEvent.click(within(table).getByRole("button", { name: "Add NZBdemo" }));
    const dialog = await screen.findByRole("dialog");
    expect((within(dialog).getByLabelText("Name") as HTMLInputElement).value).toBe("NZBdemo");
    expect((within(dialog).getByLabelText("Indexer address") as HTMLInputElement).value).toBe(
      "https://api.nzbdemo.test",
    );
    expect((within(dialog).getByLabelText("Indexer API key") as HTMLInputElement).value).toBe("");
  });

  it("asks for plain HTTP to be allowed, and warns once it is", async () => {
    const api = mockApi({
      "GET /indexers": { status: 200, body: [] },
      "POST /prowlarr/inventory": {
        status: 200,
        body: { portable: 0, blocked: 0, items: [] },
      },
    });
    renderPage(<ImportPage />);
    fireEvent.change(screen.getByLabelText("Prowlarr address"), {
      target: { value: "http://prowlarr:9696" },
    });
    fireEvent.change(screen.getByLabelText("Prowlarr API key"), { target: { value: "x" } });
    fireEvent.click(screen.getByRole("button", { name: "List Prowlarr's indexers" }));
    expect(await screen.findByText(/Plain HTTP needs/)).toBeTruthy();
    expect(api.find("POST", "/prowlarr/inventory")).toHaveLength(0);

    fireEvent.click(screen.getByLabelText("Allow plain HTTP"));
    expect(screen.getByText(/sends Prowlarr's API key unencrypted/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "List Prowlarr's indexers" }));
    expect(await screen.findByText("Prowlarr has no indexers")).toBeTruthy();
    expect(screen.queryByRole("table", { name: "Indexers in Prowlarr" })).toBeNull();
  });

  it("explains a refusal", async () => {
    mockApi({
      "GET /indexers": { status: 200, body: [] },
      "POST /prowlarr/inventory": {
        status: 502,
        body: apiError("prowlarr_auth_failed", "Prowlarr rejected the API key."),
      },
    });
    renderPage(<ImportPage />);
    fireEvent.change(screen.getByLabelText("Prowlarr address"), {
      target: { value: "https://prowlarr.example.com" },
    });
    fireEvent.change(screen.getByLabelText("Prowlarr API key"), { target: { value: "x" } });
    fireEvent.click(screen.getByRole("button", { name: "List Prowlarr's indexers" }));
    expect(await screen.findByText("Prowlarr rejected the API key.")).toBeTruthy();
  });
});

// The API's numbers are integers: a decimal would only get "The request is not valid." back.
describe("whole numbers", () => {
  it("marks decimals in the indexer form instead of sending them", async () => {
    const api = mockApi({
      "POST /indexers": { status: 201, body: indexer() },
      "GET /indexers": { status: 200, body: [] },
    });
    renderPage(<IndexerForm indexer={null} open onOpenChange={() => {}} />);
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "NZBs" } });
    fireEvent.change(screen.getByLabelText("Indexer address"), {
      target: { value: "https://nzbs.example.com" },
    });
    fireEvent.change(screen.getByLabelText("Indexer API key"), { target: { value: KEY } });
    fireEvent.change(screen.getByLabelText("Priority"), { target: { value: "2.5" } });
    fireEvent.change(screen.getByLabelText("Timeout (seconds)"), { target: { value: "10.5" } });
    fireEvent.change(screen.getByLabelText("Minimum time between requests (ms)"), {
      target: { value: "" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText("A whole number from 1 to 50.")).toBeTruthy();
    expect(screen.getByText("A whole number from 5 to 25.")).toBeTruthy();
    expect(screen.getByText("A whole number from 0 to 60,000.")).toBeTruthy();
    expect(screen.getByLabelText("Priority").getAttribute("aria-invalid")).toBe("true");
    expect(api.find("POST", "/indexers")).toHaveLength(0);

    fireEvent.change(screen.getByLabelText("Priority"), { target: { value: "3" } });
    fireEvent.change(screen.getByLabelText("Timeout (seconds)"), { target: { value: "10" } });
    fireEvent.change(screen.getByLabelText("Minimum time between requests (ms)"), {
      target: { value: "0" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("POST", "/indexers")).toHaveLength(1));
    expect(api.find("POST", "/indexers")[0]?.body).toMatchObject({
      priority: 3,
      timeout_s: 10,
      min_interval_ms: 0,
    });
  });

  it("marks decimals in a link instead of sending them", async () => {
    const api = mockApi({
      "GET /indexers": { status: 200, body: [indexer({ protocol: "torrent" })] },
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
      "PUT /instances/{id}/indexers/{indexer_id}": { status: 200, body: link() },
    });
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Instances for NZBs" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(await within(dialog).findByRole("button", { name: "Link Movies" }));
    fireEvent.change(await within(dialog).findByLabelText("Minimum seeders"), {
      target: { value: "1.5" },
    });
    fireEvent.change(within(dialog).getByLabelText("Priority in this instance"), {
      target: { value: "2.5" },
    });
    expect(within(dialog).getByText("A whole number from 0 to 1,000.")).toBeTruthy();
    expect(within(dialog).getByText("A whole number from 1 to 50.")).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(api.find("PUT", "/instances/1/indexers/1")).toHaveLength(0);

    fireEvent.change(within(dialog).getByLabelText("Minimum seeders"), { target: { value: "2" } });
    fireEvent.change(within(dialog).getByLabelText("Priority in this instance"), {
      target: { value: "5" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/instances/1/indexers/1")).toHaveLength(1));
    expect(api.find("PUT", "/instances/1/indexers/1")[0]?.body).toMatchObject({
      min_seeders: 2,
      priority: 5,
    });
  });

  it("refuses more link categories than the API takes", async () => {
    const many = Array.from({ length: 65 }, (_, i) => 2000 + i);
    const api = mockApi({
      "GET /indexers": {
        status: 200,
        body: [
          indexer({
            caps: {
              modes: ["search"],
              categories: many.map((id) => ({ id, name: `Cat ${id}`, subs: [] })),
            },
            links: [link({ categories: many })],
          }),
        ],
      },
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
      "PUT /instances/{id}/indexers/{indexer_id}": { status: 200, body: link() },
    });
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Instances for NZBs" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(await within(dialog).findByRole("button", { name: "Edit Movies" }));
    expect(
      await within(dialog).findByText("Tick at most 64 categories; 65 are ticked."),
    ).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(api.find("PUT", "/instances/1/indexers/1")).toHaveLength(0);

    fireEvent.click(within(dialog).getByLabelText("2064 Cat 2064"));
    expect(within(dialog).queryByText(/Tick at most 64 categories/)).toBeNull();
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/instances/1/indexers/1")).toHaveLength(1));
    const body = api.find("PUT", "/instances/1/indexers/1")[0]?.body as { categories: number[] };
    expect(body.categories).toHaveLength(64);
  });

  it("marks a decimal sync interval instead of sending it", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
      "GET /indexers": { status: 200, body: [] },
      "GET /instances/{id}/proxy-key": { status: 200, body: { configured: false } },
      "GET /instances/{id}/indexer-sync": { status: 200, body: SYNC_OFF },
      "PUT /instances/{id}/indexer-sync": { status: 200, body: SYNC_OFF },
    });
    renderPage(<SyncPage />);
    const form = await screen.findByRole("form", { name: "Sync settings for Movies" });
    fireEvent.change(within(form).getByLabelText(/Check for changes every/), {
      target: { value: "1.5" },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Save settings" }));
    expect(await within(form).findByText("A whole number from 1 to 168.")).toBeTruthy();
    expect(api.find("PUT", "/instances/1/indexer-sync")).toHaveLength(0);
  });
});

describe("indexer queries", () => {
  it("cancel their requests once nothing on screen reads them any more", async () => {
    const seen: Request[] = [];
    vi.stubGlobal("fetch", (r: Request) => {
      seen.push(r);
      return new Promise<Response>(() => {});
    });
    function Readers() {
      useIndexers();
      useSyncSettings(1);
      useProxyKeyStatus(1);
      useCacheStats();
      useIndexerStats({ days: 30 });
      return null;
    }
    const view = renderPage(<Readers />);
    const paths = [
      "/indexers",
      "/instances/1/indexer-sync",
      "/instances/1/proxy-key",
      "/cache",
      "/indexers/stats",
    ];
    const requests = () =>
      paths.map((p) => seen.find((r) => new URL(r.url).pathname.endsWith(`/api/v1${p}`)));
    await waitFor(() => expect(requests().every(Boolean)).toBe(true));
    expect(requests().map((r) => r?.signal.aborted)).toEqual(paths.map(() => false));
    view.unmount();
    expect(requests().map((r) => r?.signal.aborted)).toEqual(paths.map(() => true));
  });
});

describe("indexer bulk actions", () => {
  const rows = () => [
    indexer({ id: 1, name: "Alpha" }),
    indexer({ id: 2, name: "Beta" }),
    indexer({ id: 3, name: "Gamma" }),
  ];

  it("tests every indexer with its stored connection and shows each result", async () => {
    const api = mockApi({
      "GET /indexers": { status: 200, body: rows() },
      "POST /indexers/test": (c) => {
        const id = (c.body as { indexer_id: number }).indexer_id;
        return id === 2
          ? { status: 200, body: { ok: false, code: "indexer_auth_failed", message: "refused" } }
          : { status: 200, body: { ok: true } };
      },
    });
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Test all" }));
    await waitFor(() => expect(screen.getAllByText("Test passed.")).toHaveLength(2));
    expect(screen.getByText(/Test failed: The indexer refused the API key/)).toBeTruthy();
    const sent = api.find("POST", "/indexers/test").map((c) => c.body as Record<string, unknown>);
    expect(sent.map((b) => b.indexer_id).sort()).toEqual([1, 2, 3]);
    expect(sent.every((b) => !("api_key" in b))).toBe(true);

    // One row on its own.
    fireEvent.click(screen.getByRole("button", { name: "Test Gamma" }));
    await waitFor(() => expect(api.find("POST", "/indexers/test")).toHaveLength(4));
  });

  it("acts on the chosen indexers in one request", async () => {
    const api = mockApi({
      "GET /indexers": { status: 200, body: rows() },
      "POST /indexers/bulk": (c) => ({
        status: 200,
        body: { changed: (c.body as { ids: number[] }).ids, links_added: 0 },
      }),
    });
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("checkbox", { name: "Choose Alpha" }));
    fireEvent.click(screen.getByRole("checkbox", { name: "Choose Gamma" }));
    const bar = screen.getByRole("group", { name: "Chosen indexers" });
    expect(within(bar).getByText("2 indexers chosen")).toBeTruthy();
    fireEvent.click(within(bar).getByRole("button", { name: "Disable" }));
    await waitFor(() => expect(api.find("POST", "/indexers/bulk")).toHaveLength(1));
    expect(api.find("POST", "/indexers/bulk")[0]?.body).toEqual({ ids: [1, 3], action: "disable" });
    // Done: the choice is cleared.
    await waitFor(() =>
      expect(screen.queryByRole("group", { name: "Chosen indexers" })).toBeNull(),
    );

    fireEvent.click(screen.getByRole("checkbox", { name: "Choose all" }));
    fireEvent.click(screen.getByRole("button", { name: "Edit" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.change(within(dialog).getByLabelText("Priority (1–50)"), { target: { value: "5" } });
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "No download limit" }));
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("POST", "/indexers/bulk")).toHaveLength(2));
    expect(api.find("POST", "/indexers/bulk")[1]?.body).toEqual({
      ids: [1, 2, 3],
      action: "edit",
      edit: { priority: 5, grabs_per_day: null },
    });
  });
});

describe("indexer bulk fixes", () => {
  const rows = () => [indexer({ id: 1, name: "Alpha" }), indexer({ id: 2, name: "Beta" })];

  it("reloads the list after a stored test, which clears a backoff on the server", async () => {
    const api = mockApi({
      "GET /indexers": { status: 200, body: rows() },
      "POST /indexers/test": { status: 200, body: { ok: true } },
    });
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Test Alpha" }));
    await screen.findByText("Test passed.");
    await waitFor(() => expect(api.find("GET", "/indexers").length).toBeGreaterThan(1));
  });

  it("edits the pacing too, in each indexer's own unit, and checks the ranges", async () => {
    const api = mockApi({
      "GET /indexers": { status: 200, body: rows() },
      "POST /indexers/bulk": (c) => ({
        status: 200,
        body: { changed: (c.body as { ids: number[] }).ids, links_added: 0 },
      }),
    });
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("checkbox", { name: "Choose all" }));
    fireEvent.click(screen.getByRole("button", { name: "Edit" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).queryByLabelText("Searches per day")).toBeNull();
    fireEvent.change(within(dialog).getByLabelText(/^Search limit/), { target: { value: "1.5" } });
    fireEvent.change(within(dialog).getByLabelText(/^Minimum time between requests/), {
      target: { value: "70000" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByText(/A whole number from 0 to 60,000/)).toBeTruthy();
    expect(within(dialog).getByText(/A whole number from 1 to 1,000,000/)).toBeTruthy();
    expect(api.find("POST", "/indexers/bulk")).toHaveLength(0);

    fireEvent.change(within(dialog).getByLabelText(/^Search limit/), { target: { value: "500" } });
    fireEvent.change(within(dialog).getByLabelText(/^Minimum time between requests/), {
      target: { value: "1000" },
    });
    fireEvent.change(within(dialog).getByLabelText(/^Requests at once/), {
      target: { value: "3" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("POST", "/indexers/bulk")).toHaveLength(1));
    expect(api.find("POST", "/indexers/bulk")[0]?.body).toEqual({
      ids: [1, 2],
      action: "edit",
      edit: { queries_per_day: 500, min_interval_ms: 1000, max_concurrent: 3 },
    });
  });

  it("says how many links a link to all made, and shows a failure without throwing", async () => {
    let fail = false;
    mockApi({
      "GET /indexers": { status: 200, body: rows() },
      "POST /indexers/bulk": () =>
        fail
          ? { status: 500, body: apiError("internal", "Something went wrong.") }
          : { status: 200, body: { changed: [1, 2], links_added: 3 } },
    });
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("checkbox", { name: "Choose all" }));
    fireEvent.click(screen.getByRole("button", { name: "Link to all instances" }));
    expect(await screen.findByText(/3 new links/)).toBeTruthy();
    fail = true;
    fireEvent.click(screen.getByRole("checkbox", { name: "Choose all" }));
    fireEvent.click(screen.getByRole("button", { name: "Enable" }));
    expect(await screen.findByText("Something went wrong.")).toBeTruthy();
  });
});

describe("limit units", () => {
  it("words the usage by what each limit counts over", () => {
    const base = {
      queries_today: 12,
      queries_per_day: 100,
      queries_unit: "day",
      queries_used: 12,
      grabs_today: 3,
      grabs_per_day: 5,
      grabs_unit: "day",
      grabs_used: 3,
    };
    // No-break spaces keep a count and its limit on one line.
    expect(usageText(base)).toBe(
      "Today: 12\u00a0of\u00a0100 searches · 3\u00a0of\u00a05 downloads",
    );
    // One download, but one of 100 searches.
    expect(usageText({ ...base, queries_today: 1, grabs_today: 1, grabs_per_day: null })).toBe(
      "Today: 1\u00a0of\u00a0100 searches · 1 download",
    );
    expect(
      usageText({
        ...base,
        queries_unit: "hour",
        queries_used: 7,
        grabs_unit: "rolling",
        grabs_used: 4,
      }),
    ).toBe(
      "Searches this hour: 7\u00a0of\u00a0100 · downloads in the last 24 hours: 4\u00a0of\u00a05",
    );
  });

  it("sends the units and the choice to keep to the reported limits", async () => {
    const api = mockApi({
      "GET /proxies": { status: 200, body: [] },
      "PUT /indexers/{id}": { status: 200, body: indexer() },
      "GET /indexers": { status: 200, body: [] },
    });
    renderPage(
      <IndexerForm
        indexer={indexer({
          queries_per_day: 60,
          reported: {
            api_max: 5000,
            grab_max: 400,
            rate_limit: null,
            rate_remaining: null,
            rate_reset_at: null,
            rate_at: null,
          },
        })}
        open
        onOpenChange={() => {}}
      />,
    );
    expect(await screen.findByLabelText("Searches per day")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Search limit counts"), { target: { value: "hour" } });
    expect(screen.getByLabelText("Searches per hour")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Download limit counts"), {
      target: { value: "rolling" },
    });
    expect(screen.getByLabelText("Downloads per 24 hours")).toBeTruthy();
    expect(
      screen.getByText(/It reports: 5,000 searches per day, 400 downloads per day\./),
    ).toBeTruthy();
    fireEvent.click(
      screen.getByRole("checkbox", { name: "Also keep to the limits the indexer reports" }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/indexers/1")).toHaveLength(1));
    expect(api.find("PUT", "/indexers/1")[0]?.body).toMatchObject({
      queries_per_day: 60,
      queries_unit: "hour",
      grabs_unit: "rolling",
      use_reported_limits: true,
    });
  });
});
