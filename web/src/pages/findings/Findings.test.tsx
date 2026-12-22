import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { answerDiscard } from "../../test/discard";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { Link, MemoryRouter, Route, Routes, useNavigate } from "react-router";
import { describe, expect, it, onTestFinished, vi } from "vitest";
import { formatCount, formatDateTime } from "../../lib/format";
import { PHONE } from "../../lib/hooks";
import { instance, item } from "../../test/fixtures";
import { apiError, mockApi, type Call } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import type { ItemSummary } from "../../api/queries";
import { buildEntries, FindingsTable } from "./FindingsTable";
import { FindingsPage } from "./FindingsPage";
import { IgnoreDialog } from "./IgnoreDialog";

const ITEMS = [item(1), item(2), item(3), item(4)];
const FACETS = {
  total: 4,
  status: { violation: 4 },
  kind: { audio: 4 },
  instance: { "1": 4 },
  blocked: 0,
};

function server(extra = {}) {
  return mockApi({
    "GET /items": { status: 200, body: { items: ITEMS, next_cursor: null } },
    "GET /items/facets": { status: 200, body: FACETS },
    "GET /instances": { status: 200, body: [] },
    "GET /languages": { status: 200, body: [] },
    ...extra,
  });
}

const renderFindings = (path = "/findings", before: string[] = []) =>
  renderPage(
    <>
      <BackButton />
      <FindingsPage />
    </>,
    { path, route: "/findings", before },
  );

/** The browser's Back button. */
function BackButton() {
  const navigate = useNavigate();
  return <button onClick={() => void navigate(-1)}>Browser back</button>;
}

const DETAIL = {
  item: item(1),
  original_language: { code: "eng", name: "English", raw: "English" },
  target: { id: 1, name: "German household" },
  fix: null,
  warnings: [],
  tags: [],
  hunt: { state: "idle", attempts: 0 },
  release_check: { running: false, error: null, last: null },
  file: null,
  trace: { accept: "fail", alternatives: [] },
};

/** The table: a tree grid while its rows are grouped and fold. */
async function grid(role = "grid") {
  return screen.findByRole(role, { name: "Findings" });
}

function rowFor(title: string) {
  const row = screen.getByRole("link", { name: title }).closest('[role="row"]');
  if (!(row instanceof HTMLElement)) throw new Error(`no row for ${title}`);
  return row;
}

/**
 * Holds back the requests `hold` picks until `release()`, after the mock API's fetch is in place.
 * An aborted one rejects, as fetch does. Every request is kept in `requests`.
 */
function holdRequests(hold: (req: Request) => boolean) {
  const inner = globalThis.fetch;
  const requests: Request[] = [];
  const held: (() => void)[] = [];
  vi.stubGlobal("fetch", (req: Request) => {
    requests.push(req);
    if (!hold(req)) return inner(req);
    return new Promise<Response>((resolve, reject) => {
      req.signal.addEventListener("abort", () => reject(req.signal.reason as Error));
      held.push(() => resolve(inner(req)));
    });
  });
  return { requests, release: () => held.splice(0).forEach((go) => go()) };
}

const isList = (req: Request) => new URL(req.url).pathname.endsWith("/api/v1/items");

/**
 * What jsdom does not lay out: rows `row` px tall (48 by default) under a 41 px header, so the
 * grid renders only a window of a long list, and a grid that scrolls when told to.
 */
function rowHeights(row = 48) {
  const proto = HTMLElement.prototype;
  const stubs: Record<string, PropertyDescriptor> = {
    offsetHeight: {
      get(this: HTMLElement) {
        if (this.hasAttribute("data-index")) return row;
        return this.getAttribute("role") === "row" ? 41 : 0;
      },
    },
    scrollHeight: {
      get(this: HTMLElement) {
        return this.getAttribute("role") === "grid" ? 100_000 : 0;
      },
    },
    scrollTo: {
      value(this: HTMLElement, to: ScrollToOptions) {
        this.scrollTop = to.top ?? this.scrollTop;
        this.dispatchEvent(new Event("scroll"));
      },
    },
  };
  for (const [prop, stub] of Object.entries(stubs)) {
    const own = Object.getOwnPropertyDescriptor(proto, prop);
    Object.defineProperty(proto, prop, { configurable: true, ...stub });
    onTestFinished(() => {
      if (own) Object.defineProperty(proto, prop, own);
      else Reflect.deleteProperty(proto, prop);
    });
  }
}

/** A phone-sized screen, where the table shows cards. */
function narrowScreen() {
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: query === PHONE,
    media: query,
    onchange: null,
    addEventListener: () => {},
    removeEventListener: () => {},
    addListener: () => {},
    removeListener: () => {},
    dispatchEvent: () => false,
  }));
}

describe("findings cards", () => {
  it("counts the items only unclear subtitle data decides and lists them on request", async () => {
    const api = server({
      "GET /items/facets": { status: 200, body: { ...FACETS, subs_unclear: 2 } },
    });
    renderFindings();
    await grid();
    expect(
      await screen.findByText(/2 items here are decided only by unclear subtitle data/),
    ).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Show them" }));
    await waitFor(() =>
      expect(api.find("GET", "/items").at(-1)?.url.searchParams.get("subs_unclear")).toBe("true"),
    );
    expect(currentLocation()).toContain("subs_unclear=true");
    expect(screen.getByText("Decided by unclear subtitle data")).toBeTruthy();
  });

  it("show each item's hunt state and last search", async () => {
    narrowScreen();
    const at = Math.floor(Date.now() / 1000) - 2 * 86400;
    server({
      "GET /items": {
        status: 200,
        body: {
          items: [item(1, { hunt_state: "exhausted", attempts: 3, last_searched_at: at })],
          next_cursor: null,
        },
      },
    });
    renderFindings();
    await grid();
    const card = rowFor("Movie 1 (2020)");
    expect(within(card).getByText("Given up")).toBeTruthy();
    expect(within(card).getByText("Hunt")).toBeTruthy();
    expect(within(card).getByText("2 days ago").getAttribute("title")).toBe(formatDateTime(at));
  });

  it("selects an item from a tap beside its small checkbox", async () => {
    narrowScreen();
    server();
    renderFindings();
    await grid();
    const box = screen.getByLabelText("Select Movie 2 (2020)");
    const target = box.parentElement;
    if (!target || target === box) throw new Error("no target around the checkbox");
    fireEvent.click(target);
    expect(rowFor("Movie 2 (2020)").getAttribute("aria-selected")).toBe("true");
    expect(screen.getByText("1 selected")).toBeTruthy();
    expect(currentLocation()).toBe("/findings");
  });

  it("can select every loaded item without a header row", async () => {
    narrowScreen();
    server();
    renderFindings();
    await grid();
    expect(screen.queryByRole("columnheader", { name: "Title" })).toBeNull();
    fireEvent.click(screen.getByText("Select all"));
    expect(screen.getByText("4 selected")).toBeTruthy();
    expect(screen.getByLabelText<HTMLInputElement>("Select all shown items").checked).toBe(true);
  });
});

describe("findings table actions", () => {
  it("ignores the selected rows with one POST to /items/actions", async () => {
    const api = server({
      "POST /items/actions": { status: 200, body: { affected: 2 } },
    });
    renderFindings();
    await grid();
    fireEvent.click(screen.getByLabelText("Select Movie 1 (2020)"));
    fireEvent.click(screen.getByLabelText("Select Movie 3 (2020)"));
    expect(screen.getByText("2 selected")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Ignore…" }));
    const dialog = await screen.findByRole("dialog", { name: "Ignore 2 items" });
    fireEvent.change(within(dialog).getByLabelText("Reason (optional)"), {
      target: { value: "  fan dub only " },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Ignore" }));

    await waitFor(() => expect(api.find("POST", "/items/actions")).toHaveLength(1));
    const [call] = api.find("POST", "/items/actions");
    expect(call?.headers.get("content-type")).toBe("application/json");
    expect(call?.body).toEqual({ action: "ignore", item_ids: [1, 3], reason: "fan dub only" });
    expect(await screen.findByText("Ignored 2 items.")).toBeTruthy();
    await waitFor(() => expect(screen.queryByText("2 selected")).toBeNull());
  });

  it("cannot be cancelled while the ignore runs, so its result still shows", async () => {
    const api = server({
      "POST /items/actions": { status: 200, body: { affected: 1 } },
    });
    const reply = api.fetch.getMockImplementation();
    if (!reply) throw new Error("mockApi answers through its implementation");
    let answer: (() => void) | undefined;
    api.fetch.mockImplementation((input, init) => {
      const method = input instanceof Request ? input.method : (init?.method ?? "GET");
      if (method !== "POST") return reply(input, init);
      return new Promise<Response>((r) => (answer = () => r(reply(input, init))));
    });
    renderFindings();
    await grid();
    fireEvent.click(screen.getByLabelText("Select Movie 2 (2020)"));
    fireEvent.click(screen.getByRole("button", { name: "Ignore…" }));
    const dialog = await screen.findByRole("dialog", { name: "Ignore 1 item" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Ignore" }));
    await waitFor(() => expect(answer).toBeDefined());
    const cancel = within(dialog).getByRole<HTMLButtonElement>("button", { name: "Cancel" });
    expect(cancel.disabled).toBe(true);
    fireEvent.click(cancel);
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    expect(screen.getByRole("dialog", { name: "Ignore 1 item" })).toBe(dialog);
    answer?.();
    expect(await screen.findByText("Ignored 1 item.")).toBeTruthy();
    expect(screen.queryByText("1 selected")).toBeNull();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("still reports an ignore whose dialog the browser closed while it ran", async () => {
    const api = server({
      "POST /items/actions": { status: 200, body: { affected: 1 } },
    });
    const reply = api.fetch.getMockImplementation();
    if (!reply) throw new Error("mockApi answers through its implementation");
    let answer: (() => void) | undefined;
    api.fetch.mockImplementation((input, init) => {
      const method = input instanceof Request ? input.method : (init?.method ?? "GET");
      if (method !== "POST") return reply(input, init);
      return new Promise<Response>((r) => (answer = () => r(reply(input, init))));
    });
    renderFindings();
    await grid();
    fireEvent.click(screen.getByLabelText("Select Movie 2 (2020)"));
    fireEvent.click(screen.getByRole("button", { name: "Ignore…" }));
    const dialog = await screen.findByRole("dialog", { name: "Ignore 1 item" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Ignore" }));
    await waitFor(() => expect(answer).toBeDefined());
    // Chrome's second Escape, which the page cannot refuse.
    fireEvent(dialog, new Event("cancel", { cancelable: false }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    // Its button says the ignore still runs.
    const bar = screen.getByRole("region", { name: "Bulk actions" });
    expect(within(bar).getByRole("button", { name: "Ignore…" }).getAttribute("aria-busy")).toBe(
      "true",
    );
    expect(
      within(bar).getByRole("button", { name: "Hunt now" }).getAttribute("aria-busy"),
    ).toBeNull();
    answer?.();
    expect(await screen.findByText("Ignored 1 item.")).toBeTruthy();
    expect(screen.queryByText("1 selected")).toBeNull();
  });

  it("takes the ignore reason on one line and sends it as one", async () => {
    const api = server({
      "POST /items/actions": { status: 200, body: { affected: 1 } },
    });
    renderFindings();
    await grid();
    fireEvent.click(screen.getByLabelText("Select Movie 2 (2020)"));
    fireEvent.click(screen.getByRole("button", { name: "Ignore…" }));
    const dialog = await screen.findByRole("dialog", { name: "Ignore 1 item" });
    const field = within(dialog).getByLabelText("Reason (optional)");
    expect(field.tagName).toBe("INPUT");
    // A tab survives a paste into a text field; the server takes no control characters.
    fireEvent.change(field, { target: { value: "fan dub\tonly" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Ignore" }));
    await waitFor(() => expect(api.find("POST", "/items/actions")).toHaveLength(1));
    expect(api.find("POST", "/items/actions")[0]?.body).toEqual({
      action: "ignore",
      item_ids: [2],
      reason: "fan dub only",
    });
  });

  it("opens the Ignore dialog on its reason and keeps a typed one from a stray close", async () => {
    server();
    renderFindings();
    await grid();
    fireEvent.click(screen.getByLabelText("Select Movie 2 (2020)"));
    fireEvent.click(screen.getByRole("button", { name: "Ignore…" }));
    const dialog = await screen.findByRole("dialog", { name: "Ignore 1 item" });
    const field = within(dialog).getByLabelText("Reason (optional)");
    expect(document.activeElement).toBe(field);
    fireEvent.change(field, { target: { value: "fan dub only" } });
    // What a browser fires on Escape (jsdom has no modal dialogs).
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    answerDiscard("Keep editing");
    expect(screen.getByRole("dialog", { name: "Ignore 1 item" })).toBe(dialog);
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    answerDiscard("Discard");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("selects a range with shift-click and unignores it", async () => {
    const api = server({
      "POST /items/actions": { status: 200, body: { affected: 3 } },
    });
    renderFindings();
    await grid();
    fireEvent.click(screen.getByLabelText("Select Movie 2 (2020)"));
    fireEvent.click(screen.getByLabelText("Select Movie 4 (2020)"), { shiftKey: true });
    expect(screen.getByText("3 selected")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Unignore" }));
    await waitFor(() => expect(api.find("POST", "/items/actions")).toHaveLength(1));
    expect(api.find("POST", "/items/actions")[0]?.body).toEqual({
      action: "unignore",
      item_ids: [2, 3, 4],
    });
  });

  it("does not stretch a shift-click range from an item the new filter left out", async () => {
    server({
      "GET /items": (call: Call) => ({
        status: 200,
        body: {
          items: call.url.searchParams.get("q") ? ITEMS.slice(2) : ITEMS,
          next_cursor: null,
        },
      }),
    });
    renderFindings();
    await grid();
    fireEvent.click(screen.getByLabelText("Select Movie 1 (2020)"));
    fireEvent.change(screen.getByLabelText("Search titles"), { target: { value: "movie" } });
    await waitFor(() => expect(screen.queryByLabelText("Select Movie 1 (2020)")).toBeNull());
    fireEvent.click(screen.getByLabelText("Select Movie 4 (2020)"), { shiftKey: true });
    expect(screen.getByText("1 selected")).toBeTruthy();
  });

  it("keeps the selection when only the sort changes", async () => {
    server();
    renderFindings();
    await grid();
    fireEvent.click(screen.getByLabelText("Select Movie 1 (2020)"));
    fireEvent.click(screen.getByLabelText("Select Movie 2 (2020)"));
    fireEvent.change(screen.getByLabelText("Sort"), { target: { value: "-title" } });
    await waitFor(() => expect(currentLocation()).toBe("/findings?sort=-title"));
    await grid();
    expect(screen.getByText("2 selected")).toBeTruthy();
    expect(screen.getByLabelText<HTMLInputElement>("Select Movie 2 (2020)").checked).toBe(true);
  });

  it("counts and acts on selected items only while they are in the list", async () => {
    let gone = false;
    const api = server({
      "GET /items": () => ({
        status: 200,
        body: { items: gone ? ITEMS.slice(1) : ITEMS, next_cursor: null },
      }),
      "GET /items/{id}": { status: 200, body: DETAIL },
      "POST /items/actions": { status: 200, body: { affected: 1 } },
    });
    renderFindings("/findings?item=1");
    await grid();
    fireEvent.click(screen.getByLabelText("Select Movie 1 (2020)"));
    fireEvent.click(screen.getByLabelText("Select Movie 2 (2020)"));
    expect(screen.getByText("2 selected")).toBeTruthy();
    // An action in the drawer refreshes the list, which no longer has Movie 1.
    gone = true;
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Rescan" }));
    expect(await screen.findByText("1 selected")).toBeTruthy();
    const bar = screen.getByRole("region", { name: "Bulk actions" });
    fireEvent.click(within(bar).getByRole("button", { name: "Rescan" }));
    await waitFor(() => expect(api.find("POST", "/items/actions")).toHaveLength(2));
    expect(api.find("POST", "/items/actions")[1]?.body).toEqual({
      action: "rescan",
      item_ids: [2],
    });
  });

  it("stops hunting a kind, or accepts the file, from the drawer", async () => {
    const api = server({
      "GET /items/{id}": {
        status: 200,
        body: {
          ...DETAIL,
          file: {
            file_id: 5,
            relative_path: "Movie 1 (2020)/Movie.1.mkv",
            size: 1_073_741_824,
            quality: { name: "Bluray-1080p", resolution: 1080, source: "bluray" },
            cf_score: 0,
            cutoff_not_met: false,
            release_langs: [],
            audio: [],
            embedded_subs: [],
            external_subs: [],
          },
          waiver: null,
        },
      },
      "PUT /items/{id}/waiver": { status: 200, body: { waiver: null } },
    });
    renderFindings("/findings?item=1");
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    const save = within(dialog).getByRole<HTMLButtonElement>("button", { name: "Save" });
    expect(save.disabled).toBe(true);
    // A note alone is no waiver: the server would store nothing, so Save stays off.
    fireEvent.change(within(dialog).getByLabelText("Note (optional)"), {
      target: { value: "fine" },
    });
    expect(save.disabled).toBe(true);
    fireEvent.change(within(dialog).getByLabelText("Note (optional)"), { target: { value: "" } });
    fireEvent.click(within(dialog).getByLabelText("Stop hunting subtitles"));
    fireEvent.click(within(dialog).getByLabelText("Accept this file"));
    fireEvent.click(save);
    await waitFor(() => expect(api.find("PUT", "/items/1/waiver")).toHaveLength(1));
    expect(api.find("PUT", "/items/1/waiver")[0]?.body).toEqual({
      kinds: ["subtitle"],
      accept_file: true,
    });
  });

  it("keeps the waiver's note and Bazarr's confirmation on a save", async () => {
    const api = server({
      "GET /items/{id}": {
        status: 200,
        body: {
          ...DETAIL,
          file: {
            file_id: 5,
            relative_path: "Movie 1 (2020)/Movie.1.mkv",
            size: 1_073_741_824,
            quality: { name: "Bluray-1080p", resolution: 1080, source: "bluray" },
            cf_score: 0,
            cutoff_not_met: false,
            release_langs: [],
            audio: [],
            embedded_subs: [],
            external_subs: [],
          },
          waiver: {
            kinds: ["audio"],
            file_kinds: ["subtitle"],
            accepted_file: false,
            file_source: "bazarr",
            note: "Dub is fine",
            updated_at: 1,
          },
        },
      },
      "PUT /items/{id}/waiver": { status: 200, body: { waiver: null } },
    });
    renderFindings("/findings?item=1");
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    expect(within(dialog).getByText(/Saving keeps it; Remove ends it too/)).toBeTruthy();
    const note = within(dialog).getByLabelText<HTMLInputElement>("Note (optional)");
    expect(note.value).toBe("Dub is fine");
    fireEvent.click(within(dialog).getByLabelText("Stop hunting quality"));
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/items/1/waiver")).toHaveLength(1));
    expect(api.find("PUT", "/items/1/waiver")[0]?.body).toEqual({
      kinds: ["audio", "quality"],
      accept_file: false,
      note: "Dub is fine",
    });
  });

  it("ignores the whole series of an episode, future episodes included, and undoes it", async () => {
    const ep = item(1, { media: "episode", series_arr_id: 9, season: 1, episode: 1 });
    let ignored: unknown = null;
    const api = server({
      "GET /items/{id}": () => ({
        status: 200,
        body: { ...DETAIL, item: ep, series_ignore: ignored },
      }),
      "PUT /instances/{id}/series/{series}/ignore": () => {
        ignored = {
          instance_id: 1,
          series_arr_id: 9,
          until: null,
          reason: null,
          episodes: 3,
          created_at: 1,
        };
        return { status: 200, body: ignored };
      },
      "DELETE /instances/{id}/series/{series}/ignore": () => ({ status: 204 }),
    });
    renderFindings("/findings?item=1");
    const dialog = await screen.findByRole("dialog", { name: /Episode|Movie 1/ });
    fireEvent.click(within(dialog).getByRole("button", { name: "Ignore series…" }));
    const ask = await screen.findByRole("dialog", { name: "Ignore this series" });
    // A pasted tab or line break would be refused by the server; it becomes a space.
    fireEvent.change(within(ask).getByLabelText("Reason (optional)"), {
      target: { value: "Wrong\tseries " },
    });
    fireEvent.click(within(ask).getByRole("button", { name: "Ignore" }));
    await waitFor(() => expect(api.find("PUT", "/instances/1/series/9/ignore")).toHaveLength(1));
    expect(api.find("PUT", "/instances/1/series/9/ignore")[0]?.body).toEqual({
      reason: "Wrong series",
    });
    fireEvent.click(await screen.findByRole("button", { name: "Unignore series" }));
    await waitFor(() => expect(api.find("DELETE", "/instances/1/series/9/ignore")).toHaveLength(1));
  });

  it("opens the series ignore fresh each time: no old reason, no old error", async () => {
    const ep = item(1, { media: "episode", series_arr_id: 9, season: 1, episode: 1 });
    server({
      "GET /items/{id}": { status: 200, body: { ...DETAIL, item: ep, series_ignore: null } },
      "PUT /instances/{id}/series/{series}/ignore": {
        status: 500,
        body: apiError("internal", "Something went wrong.", "req-9"),
      },
    });
    renderFindings("/findings?item=1");
    const drawer = await screen.findByRole("dialog", { name: /Episode|Movie 1/ });
    fireEvent.click(within(drawer).getByRole("button", { name: "Ignore series…" }));
    let ask = await screen.findByRole("dialog", { name: "Ignore this series" });
    fireEvent.change(within(ask).getByLabelText("Reason (optional)"), {
      target: { value: "Wrong series" },
    });
    fireEvent.click(within(ask).getByRole("button", { name: "Ignore" }));
    expect(await within(ask).findByText(/went wrong/)).toBeTruthy();
    fireEvent.click(within(ask).getByRole("button", { name: "Cancel" }));
    await waitFor(() =>
      expect(screen.queryByRole("dialog", { name: "Ignore this series" })).toBeNull(),
    );
    fireEvent.click(within(drawer).getByRole("button", { name: "Ignore series…" }));
    ask = await screen.findByRole("dialog", { name: "Ignore this series" });
    expect((within(ask).getByLabelText("Reason (optional)") as HTMLInputElement).value).toBe("");
    expect(within(ask).queryByText(/went wrong/)).toBeNull();
  });

  it("says visibly what a bulk action did, skipped items included, and blocks a second one", async () => {
    server({ "POST /items/actions": { status: 200, body: { affected: 1 } } });
    renderFindings();
    await grid();
    fireEvent.click(screen.getByLabelText("Select Movie 1 (2020)"));
    fireEvent.click(screen.getByLabelText("Select Movie 2 (2020)"));
    const bar = screen.getByRole("region", { name: "Bulk actions" });
    fireEvent.click(within(bar).getByRole("button", { name: "Hunt now" }));
    // While it runs, no other action can start.
    expect(within(bar).getByRole("button", { name: "Reset" })).toHaveProperty("disabled", true);
    const note = await screen.findByText(
      "Hunt queued for 1 item. 1 item skipped: ignored, or a search for it is still running.",
    );
    expect(note.closest(".visually-hidden")).toBeNull();
    expect(note.getAttribute("role")).toBe("status");
  });

  it("does not bring an old result note back when a later selection is cleared", async () => {
    server({ "POST /items/actions": { status: 200, body: { affected: 1 } } });
    renderFindings();
    await grid();
    fireEvent.click(screen.getByLabelText("Select Movie 1 (2020)"));
    fireEvent.click(screen.getByRole("button", { name: "Rescan" }));
    expect(await screen.findByText("Rescan requested for 1 item.")).toBeTruthy();
    fireEvent.click(screen.getByLabelText("Select Movie 2 (2020)"));
    fireEvent.click(screen.getByRole("button", { name: "Clear selection" }));
    expect(screen.queryByText("Rescan requested for 1 item.")).toBeNull();
  });

  it("shows the server's error and request id when an action fails", async () => {
    server({
      "POST /items/actions": {
        status: 400,
        body: apiError("invalid", "until must be in the future.", "req-77"),
      },
    });
    renderFindings();
    await grid();
    fireEvent.click(screen.getByLabelText("Select all shown items"));
    expect(screen.getByText("4 selected")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Ignore…" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Ignore" }));
    const alert = await within(dialog).findByRole("alert");
    expect(alert.textContent).toContain("until must be in the future.");
    expect(alert.textContent).toContain("req-77");
  });

  it("says the count failed instead of counting for ever, and asks again on request", async () => {
    let up = false;
    server({
      "GET /items/facets": () =>
        up
          ? { status: 200, body: FACETS }
          : { status: 400, body: apiError("invalid", "The count failed.") },
    });
    renderFindings();
    await grid();
    await screen.findByText("The count failed.");
    expect(screen.queryByText("Counting…")).toBeNull();
    expect(screen.getByText("Could not count them")).toBeTruthy();
    up = true;
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("4 items match")).toBeTruthy();
    expect(screen.queryByText("The count failed.")).toBeNull();
  });

  it("does not show a failed action's error on the next selection", async () => {
    server({
      "POST /items/actions": { status: 400, body: apiError("invalid", "Hunting failed.") },
    });
    renderFindings();
    await grid();
    fireEvent.click(screen.getByLabelText("Select Movie 1 (2020)"));
    fireEvent.click(screen.getByRole("button", { name: "Hunt now" }));
    await screen.findByText("Hunting failed.");
    fireEvent.click(screen.getByRole("button", { name: "Clear selection" }));
    fireEvent.click(screen.getByLabelText("Select Movie 2 (2020)"));
    expect(screen.getByText("1 selected")).toBeTruthy();
    await waitFor(() => expect(screen.queryByText("Hunting failed.")).toBeNull());
  });

  it("does not show a failed release check's error on the next selection", async () => {
    server({
      "POST /items/release-checks": { status: 400, body: apiError("invalid", "Checking failed.") },
    });
    renderFindings();
    await grid();
    fireEvent.click(screen.getByLabelText("Select Movie 1 (2020)"));
    fireEvent.click(screen.getByRole("button", { name: "Check releases" }));
    await screen.findByText("Checking failed.");
    fireEvent.click(screen.getByRole("button", { name: "Clear selection" }));
    fireEvent.click(screen.getByLabelText("Select Movie 2 (2020)"));
    expect(screen.getByText("1 selected")).toBeTruthy();
    await waitFor(() => expect(screen.queryByText("Checking failed.")).toBeNull());
  });

  it("drops a failed ignore's error with the drawer's dialog", async () => {
    server({
      "GET /items/{id}": { status: 200, body: DETAIL },
      "GET /hunts": { status: 200, body: [] },
      "POST /items/actions": { status: 400, body: apiError("invalid", "Ignoring failed.") },
    });
    renderFindings("/findings?item=1");
    const drawer = await screen.findByRole("dialog");
    fireEvent.click(await within(drawer).findByRole("button", { name: "Ignore…" }));
    const open = () => screen.getAllByRole("dialog").at(-1) as HTMLElement;
    await waitFor(() => expect(screen.getAllByRole("dialog")).toHaveLength(2));
    fireEvent.click(within(open()).getByRole("button", { name: "Ignore" }));
    await within(open()).findByText("Ignoring failed.");
    fireEvent.click(within(open()).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.getAllByRole("dialog")).toHaveLength(1));
    expect(screen.queryByText("Ignoring failed.")).toBeNull();
  });

  it("keeps focus in the grid when the refreshed list drops the focused row", async () => {
    let ignored = false;
    server({
      "GET /items": () => ({
        status: 200,
        body: { items: ignored ? ITEMS.filter((i) => i.id !== 2) : ITEMS, next_cursor: null },
      }),
      "POST /items/actions": () => {
        ignored = true;
        return { status: 200, body: { affected: 1 } };
      },
    });
    let armed = false;
    const { release } = holdRequests((req) => armed && isList(req));
    // Ignored items leave a list of violations.
    renderFindings("/findings?status=violation");
    await grid();
    const row = rowFor("Movie 2 (2020)");
    row.focus();
    fireEvent.keyDown(row, { key: " " });
    armed = true;
    const ignore = screen.getByRole("button", { name: "Ignore…" });
    ignore.focus();
    fireEvent.click(ignore);
    const dialog = await screen.findByRole("dialog", { name: "Ignore 1 item" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Ignore" }));
    await waitFor(() => expect(document.activeElement).toBe(rowFor("Movie 2 (2020)")));
    armed = false;
    release();
    await waitFor(() => expect(screen.queryByRole("link", { name: "Movie 2 (2020)" })).toBeNull());
    expect(document.activeElement).toBe(rowFor("Movie 3 (2020)"));
  });

  it("moves with the arrow keys, toggles with Space and opens the drawer with Enter", async () => {
    server({
      "GET /items/{id}": { status: 404, body: apiError("not_found", "Not found.") },
    });
    renderFindings();
    const g = await grid();
    const first = rowFor("Movie 1 (2020)");
    first.focus();
    fireEvent.keyDown(g, { key: "ArrowDown" });
    await waitFor(() => expect(document.activeElement).toBe(rowFor("Movie 2 (2020)")));
    fireEvent.keyDown(g, { key: " " });
    expect(rowFor("Movie 2 (2020)").getAttribute("aria-selected")).toBe("true");
    fireEvent.keyDown(g, { key: "Enter" });
    await waitFor(() => expect(currentLocation()).toBe("/findings?item=2"));
  });
});

describe("findings keyboard", () => {
  const qc = new QueryClient();
  const table = (items: ItemSummary[], onSelectedChange: (ids: Set<number>) => void) => (
    <QueryClientProvider client={qc}>
      <MemoryRouter>
        <FindingsTable
          items={items}
          group={false}
          narrow={false}
          selected={new Set()}
          onSelectedChange={onSelectedChange}
          itemLink={(id) => `?item=${id}`}
          onOpen={() => {}}
          hasMore={false}
          loadingMore={false}
          loadError={null}
          fetching={false}
          onLoadMore={() => {}}
          restoreKey="default"
        />
      </MemoryRouter>
    </QueryClientProvider>
  );

  it("acts on the focused row after a refresh drops a row above it", () => {
    const onSelectedChange = vi.fn();
    const { rerender } = render(table(ITEMS, onSelectedChange));
    rowFor("Movie 3 (2020)").focus();
    rerender(table(ITEMS.slice(1), onSelectedChange));
    const row = rowFor("Movie 3 (2020)");
    expect(document.activeElement).toBe(row);
    expect(row.tabIndex).toBe(0);
    fireEvent.keyDown(row, { key: " " });
    expect(onSelectedChange).toHaveBeenLastCalledWith(new Set([3]));
  });

  it("leaves Space and Enter on the select-all checkbox to the checkbox", async () => {
    server();
    renderFindings();
    await grid();
    const all = screen.getByLabelText("Select all shown items");
    all.focus();
    expect(fireEvent.keyDown(all, { key: " " })).toBe(true);
    expect(fireEvent.keyDown(all, { key: "Enter" })).toBe(true);
    // Neither selected a row nor opened one.
    expect(screen.queryByRole("region", { name: "Bulk actions" })).toBeNull();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("scrolls a row reached with the arrow keys wholly into view below the header", async () => {
    rowHeights();
    const many = Array.from({ length: 100 }, (_, i) => item(i + 1));
    server({ "GET /items": { status: 200, body: { items: many, next_cursor: null } } });
    renderFindings();
    const g = await grid();
    rowFor("Movie 1 (2020)").focus();
    for (let i = 2; i <= 20; i++) {
      fireEvent.keyDown(document.activeElement as HTMLElement, { key: "ArrowDown" });
      await waitFor(() => expect(document.activeElement).toBe(rowFor(`Movie ${i} (2020)`)));
    }
    expect(g.scrollTop).toBeGreaterThan(0);
    // Row 20 ends below the 41 px header and 20 rows of 48 px; the grid shows 800 px.
    expect(41 + 20 * 48).toBeLessThanOrEqual(g.scrollTop + 800);
  });

  it("keeps a row in the tab order when the active one is scrolled out of the window", async () => {
    rowHeights();
    const many = Array.from({ length: 300 }, (_, i) => item(i + 1));
    server({ "GET /items": { status: 200, body: { items: many, next_cursor: null } } });
    renderFindings();
    const g = await grid();
    g.scrollTop = 125 * 48;
    fireEvent.scroll(g);
    await waitFor(() =>
      expect(within(g).queryByRole("link", { name: "Movie 1 (2020)" })).toBeNull(),
    );
    const stops = g.querySelectorAll('[role="row"][tabindex="0"]');
    expect(stops).toHaveLength(1);
    expect(stops[0]?.textContent).toContain("Movie 126 (2020)");
  });

  it("keeps the focused row, and its focus, while it is scrolled out of the window", async () => {
    rowHeights();
    const many = Array.from({ length: 300 }, (_, i) => item(i + 1));
    server({ "GET /items": { status: 200, body: { items: many, next_cursor: null } } });
    renderFindings();
    const g = await grid();
    const scrollAway = async () => {
      g.scrollTop = 125 * 48;
      fireEvent.scroll(g);
      await waitFor(() =>
        expect(within(g).queryByRole("link", { name: "Movie 3 (2020)" })).toBeNull(),
      );
    };
    rowFor("Movie 1 (2020)").focus();
    await scrollAway();
    expect(document.activeElement).toBe(rowFor("Movie 1 (2020)"));
    expect(g.querySelectorAll('[role="row"][tabindex="0"]')).toHaveLength(1);
    // The arrow keys go on from it.
    fireEvent.keyDown(document.activeElement as HTMLElement, { key: "ArrowDown" });
    await waitFor(() => expect(document.activeElement).toBe(rowFor("Movie 2 (2020)")));
    // Once focus has left the grid, the row goes with the window, as does its tab stop.
    screen.getByLabelText("Search titles").focus();
    await scrollAway();
    expect(within(g).queryByRole("link", { name: "Movie 2 (2020)" })).toBeNull();
    const stops = g.querySelectorAll('[role="row"][tabindex="0"]');
    expect(stops).toHaveLength(1);
    expect(stops[0]?.textContent).toContain("Movie 126 (2020)");
  });

  it("keeps the focused row scrolled out of the window while another window has focus", async () => {
    rowHeights();
    const many = Array.from({ length: 300 }, (_, i) => item(i + 1));
    server({ "GET /items": { status: 200, body: { items: many, next_cursor: null } } });
    renderFindings();
    const g = await grid();
    const row = rowFor("Movie 1 (2020)");
    row.focus();
    g.scrollTop = 125 * 48;
    fireEvent.scroll(g);
    await waitFor(() =>
      expect(within(g).queryByRole("link", { name: "Movie 3 (2020)" })).toBeNull(),
    );
    // Alt-Tab: the row hears of a blur to nowhere, yet stays the document's focused element.
    fireEvent.blur(row, { relatedTarget: null });
    expect(document.activeElement).toBe(row);
    await new Promise((r) => setTimeout(r, 50));
    expect(row.isConnected).toBe(true);
    expect(document.activeElement).toBe(row);
  });
});

describe("returning to findings", () => {
  /** Findings, and an instance page it links to whose Back button returns to it. */
  function renderWithInstance(gcTime = Infinity) {
    const qc = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime } } });
    render(
      <QueryClientProvider client={qc}>
        <MemoryRouter initialEntries={["/findings"]}>
          <Routes>
            <Route
              path="/findings"
              element={
                <>
                  <Link to="/instances/1">Radarr</Link>
                  <FindingsPage />
                </>
              }
            />
            <Route path="/instances/:id" element={<BackButton />} />
          </Routes>
        </MemoryRouter>
      </QueryClientProvider>,
    );
  }

  /** The title in the row at the top of the grid's view, just below its header. */
  function topRow(g: HTMLElement, scrolled = g.scrollTop) {
    const rows = [...g.querySelectorAll<HTMLElement>('[role="row"][data-index]')];
    const top = rows.find((r) => {
      const y = Number(/translateY\((-?[\d.]+)px\)/.exec(r.style.transform)?.[1]);
      return y <= scrolled && scrolled < y + r.offsetHeight;
    });
    return top?.querySelector("a")?.textContent;
  }

  it("puts the list back where it was scrolled", async () => {
    rowHeights();
    const many = Array.from({ length: 300 }, (_, i) => item(i + 1));
    server({ "GET /items": { status: 200, body: { items: many, next_cursor: null } } });
    renderWithInstance();
    const before = await grid();
    before.scrollTop = 1000;
    fireEvent.scroll(before);
    fireEvent.click(screen.getByRole("link", { name: "Radarr" }));
    fireEvent.click(await screen.findByRole("button", { name: "Browser back" }));
    const after = await grid();
    expect(after).not.toBe(before);
    await waitFor(() => expect(after.scrollTop).toBe(1000));
  });

  it("keeps the place as long as the list, though it was first saved long before", async () => {
    // The query cache's garbage collection timers (this gcTime), held to be run by hand.
    const GC = 123_457;
    const gc = new Map<unknown, () => void>();
    const { setTimeout: set, clearTimeout: clear } = globalThis;
    vi.stubGlobal("setTimeout", (run: () => void, ms?: number) => {
      if (ms !== GC) return set(run, ms);
      const id = {};
      gc.set(id, run);
      return id;
    });
    vi.stubGlobal("clearTimeout", (id: ReturnType<typeof setTimeout>) => {
      if (!gc.delete(id)) clear(id);
    });
    rowHeights();
    const many = Array.from({ length: 300 }, (_, i) => item(i + 1));
    server({
      "GET /items": { status: 200, body: { items: many, next_cursor: null } },
      "GET /items/{id}": { status: 200, body: DETAIL },
    });
    renderWithInstance(GC);
    const before = await grid();
    before.scrollTop = 1000;
    fireEvent.scroll(before);
    // Opening a drawer saves the list's place under its entry; closing it returns there.
    fireEvent.click(within(before).getByRole("link", { name: "Movie 25 (2020)" }));
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Close details" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    const running = [...gc.keys()];
    // Much later the user leaves, which saves the place again, and the first save's time is up.
    fireEvent.click(screen.getByRole("link", { name: "Radarr" }));
    await screen.findByRole("button", { name: "Browser back" });
    act(() => {
      for (const id of running) {
        const run = gc.get(id);
        gc.delete(id);
        run?.();
      }
    });
    fireEvent.click(screen.getByRole("button", { name: "Browser back" }));
    const after = await grid();
    await waitFor(() => expect(after.scrollTop).toBe(1000));
  });

  it("puts phone cards back at the same card, though they are taller than estimated", async () => {
    narrowScreen();
    rowHeights(200);
    const many = Array.from({ length: 300 }, (_, i) => item(i + 1));
    server({ "GET /items": { status: 200, body: { items: many, next_cursor: null } } });
    renderWithInstance();
    const before = await grid();
    // On a phone the page scrolls, not the grid.
    const scrollPage = (y: number) => {
      vi.stubGlobal("scrollY", y);
      fireEvent.scroll(window);
    };
    onTestFinished(() => void vi.unstubAllGlobals());
    // The first cards, laid out (and measured) when the list appears, are 200 px each.
    scrollPage(2000);
    const top = topRow(before, window.scrollY);
    expect(top).toBe("Movie 11 (2020)");
    fireEvent.click(screen.getByRole("link", { name: "Radarr" }));
    const back = await screen.findByRole("button", { name: "Browser back" });
    scrollPage(0);
    vi.stubGlobal("scrollTo", (to: ScrollToOptions) => scrollPage(to.top ?? 0));
    fireEvent.click(back);
    const after = await grid();
    await waitFor(() => expect(topRow(after, window.scrollY)).toBe(top));
    expect(window.scrollY).toBe(2000);
  });
});

describe("findings requests", () => {
  it("cancels the list request of a sort the user has already left", async () => {
    server();
    const { requests } = holdRequests(
      (req) => isList(req) && !new URL(req.url).search.includes("sort"),
    );
    renderFindings();
    await waitFor(() => expect(requests.filter(isList)).toHaveLength(1));
    fireEvent.change(screen.getByLabelText("Sort"), { target: { value: "-title" } });
    await grid();
    const [left, current] = requests.filter(isList);
    expect(left?.signal.aborted).toBe(true);
    expect(current?.signal.aborted).toBe(false);
  });

  it("loads the next page after a running refresh instead of cancelling it", async () => {
    rowHeights();
    const many = Array.from({ length: 100 }, (_, i) => item(i + 1));
    const api = server({
      "GET /items": (call: Call) => ({
        status: 200,
        body: call.url.searchParams.get("cursor")
          ? { items: [item(101)], next_cursor: null }
          : { items: many, next_cursor: "c2" },
      }),
      "POST /items/actions": { status: 200, body: { affected: 1 } },
    });
    let armed = false;
    const { requests, release } = holdRequests((req) => armed && isList(req));
    const nextPages = () => api.calls.filter((c) => c.url.searchParams.has("cursor"));
    renderFindings();
    const g = await grid();
    expect(nextPages()).toHaveLength(0);

    // An action refreshes the list; the user scrolls to its end while that runs.
    armed = true;
    fireEvent.click(screen.getByLabelText("Select Movie 1 (2020)"));
    fireEvent.click(screen.getByRole("button", { name: "Rescan" }));
    await waitFor(() => expect(requests.filter(isList)).toHaveLength(2));
    g.scrollTop = 100 * 48;
    fireEvent.scroll(g);
    await within(g).findByRole("button", { name: "Load more" });
    const refresh = requests.filter(isList)[1];
    expect(refresh?.signal.aborted).toBe(false);
    expect(nextPages()).toHaveLength(0);

    armed = false;
    release();
    await waitFor(() => expect(nextPages()).toHaveLength(1));
    expect(refresh?.signal.aborted).toBe(false);
  });
});

describe("findings times", () => {
  it("give the exact time of a relative one, in the list and in the drawer", async () => {
    const at = Math.floor(Date.now() / 1000) - 3 * 3600;
    server({
      "GET /items": {
        status: 200,
        body: { items: [item(1, { last_searched_at: at })], next_cursor: null },
      },
      "GET /items/{id}": {
        status: 200,
        body: { ...DETAIL, hunt: { state: "idle", attempts: 1, last_searched_at: at } },
      },
    });
    renderFindings("/findings?item=1");
    await grid();
    const cell = within(rowFor("Movie 1 (2020)")).getByText("3 hours ago");
    expect(cell.tagName).toBe("TIME");
    expect(cell.getAttribute("title")).toBe(formatDateTime(at));
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    const searched = (await within(dialog).findByText("Last searched")).nextElementSibling;
    expect(searched?.querySelector("time")?.getAttribute("title")).toBe(formatDateTime(at));
  });
});

describe("findings counts", () => {
  it("are grouped like every other count, as in the Ignore dialog's title", () => {
    render(
      <IgnoreDialog
        count={1500}
        open
        onOpenChange={() => {}}
        onConfirm={() => {}}
        busy={false}
        error={null}
      />,
    );
    expect(screen.getByRole("dialog", { name: `Ignore ${formatCount(1500)} items` })).toBeTruthy();
  });
});

describe("findings loading", () => {
  it("tells screen readers the list and the details are loading", async () => {
    server({ "GET /items/{id}": { status: 200, body: DETAIL } });
    const { release } = holdRequests(
      (req) => isList(req) || new URL(req.url).pathname.endsWith("/items/1"),
    );
    renderFindings("/findings?item=1");
    await waitFor(() =>
      expect(screen.getAllByRole("status").map((el) => el.textContent)).toContain(
        "Loading findings…",
      ),
    );
    const dialog = await screen.findByRole("dialog", { name: "Item" });
    await waitFor(() =>
      expect(within(dialog).getByRole("status").textContent).toBe("Loading details…"),
    );
    release();
    await grid();
    await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
  });
});

describe("findings paging", () => {
  it("lists an item a later page brings again only once, where it came first", async () => {
    // By "Recently searched" an item searched while paging comes again at the end.
    server({
      "GET /items": (call: Call) =>
        !call.url.searchParams.get("cursor")
          ? { status: 200, body: { items: ITEMS, next_cursor: "c2" } }
          : { status: 200, body: { items: [item(2), item(5)], next_cursor: null } },
    });
    renderFindings("/findings?sort=last_searched");
    const g = await grid();
    expect(await within(g).findByRole("link", { name: "Movie 5 (2020)" })).toBeTruthy();
    expect(within(g).getAllByRole("link", { name: "Movie 2 (2020)" })).toHaveLength(1);
    const names = within(g)
      .getAllByRole("link", { name: /^Movie \d/ })
      .map((l) => l.textContent);
    expect(names.indexOf("Movie 2 (2020)")).toBeLessThan(names.indexOf("Movie 3 (2020)"));
  });
});

describe("findings errors", () => {
  it("keeps the loaded rows when the next page fails, and retries it on request", async () => {
    let fail = true;
    const api = server({
      "GET /items": (call: Call) =>
        !call.url.searchParams.get("cursor")
          ? { status: 200, body: { items: ITEMS, next_cursor: "c2" } }
          : fail
            ? { status: 502, body: apiError("unavailable", "The server is busy.", "req-9") }
            : { status: 200, body: { items: [item(5)], next_cursor: null } },
    });
    const nextPages = () => api.calls.filter((c) => c.url.searchParams.has("cursor"));
    renderFindings();
    const g = await grid();
    const alert = await within(g).findByRole("alert");
    expect(alert.textContent).toContain("The server is busy.");
    expect(alert.textContent).toContain("req-9");
    expect(within(g).getByRole("link", { name: "Movie 4 (2020)" })).toBeTruthy();
    // It waits for the user instead of asking again by itself.
    await new Promise((r) => setTimeout(r, 100));
    expect(nextPages()).toHaveLength(1);

    fail = false;
    fireEvent.click(within(g).getByRole("button", { name: "Retry" }));
    expect(await within(g).findByRole("link", { name: "Movie 5 (2020)" })).toBeTruthy();
    expect(within(g).queryByRole("alert")).toBeNull();
  });

  it("keeps a failed next page's error in the table while a later refresh runs", async () => {
    server({
      "GET /items": (call: Call) =>
        call.url.searchParams.get("cursor")
          ? { status: 502, body: apiError("unavailable", "The server is busy.", "req-9") }
          : { status: 200, body: { items: ITEMS, next_cursor: "c2" } },
      "POST /items/actions": { status: 200, body: { affected: 1 } },
    });
    let armed = false;
    const { requests, release } = holdRequests((req) => armed && isList(req));
    renderFindings();
    const g = await grid();
    await within(g).findByRole("alert");
    // An action refreshes the list, which takes a while.
    armed = true;
    fireEvent.click(screen.getByLabelText("Select Movie 1 (2020)"));
    fireEvent.click(screen.getByRole("button", { name: "Rescan" }));
    await waitFor(() => expect(requests.filter(isList)).toHaveLength(3));
    // Still the next page's error, where it was, and not given as a failed refresh.
    expect(within(g).getByRole("alert").textContent).toContain("The server is busy.");
    expect(within(g).getByRole("button", { name: "Retry" })).toBeTruthy();
    expect(screen.getAllByRole("alert").filter((a) => !g.contains(a))).toEqual([]);
    armed = false;
    release();
    await waitFor(() => expect(requests.filter(isList).length).toBeGreaterThan(3));
  });

  it("keeps the table when a refresh fails, with the error and a retry above it", async () => {
    let fail = false;
    const api = server({
      "GET /items": () =>
        fail
          ? { status: 500, body: apiError("internal", "Something went wrong.", "req-5") }
          : { status: 200, body: { items: ITEMS, next_cursor: null } },
      "POST /items/actions": { status: 200, body: { affected: 1 } },
    });
    renderFindings();
    const g = await grid();
    fail = true;
    fireEvent.click(screen.getByLabelText("Select Movie 1 (2020)"));
    fireEvent.click(screen.getByRole("button", { name: "Rescan" }));
    const alert = await screen.findByText("Request ID: req-5");
    expect(screen.getByRole("grid", { name: "Findings" })).toBe(g);
    expect(g.contains(alert)).toBe(false);

    fail = false;
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(screen.queryByText("Request ID: req-5")).toBeNull());
    expect(api.find("GET", "/items").length).toBeGreaterThanOrEqual(3);
  });
});

describe("item drawer", () => {
  it("renders the evidence and the evaluation trace from ?item=", async () => {
    server({
      "GET /items/{id}": {
        status: 200,
        body: {
          item: item(1, {
            has_poster: true,
            kinds: ["subtitle"],
            blocked_reason: "extras_not_imported",
          }),
          original_language: { code: "eng", name: "English", raw: "English" },
          target: { id: 1, name: "German household" },
          fix: "Turn on Import Extra Files.",
          warnings: [],
          tags: ["4k"],
          hunt: { state: "idle", attempts: 0 },
          release_check: { running: false, error: null, last: null },
          file: {
            file_id: 1,
            relative_path: "Movie 1 (2020)/Movie.1.mkv",
            release_name: "Movie.1.2020.1080p",
            size: 1_073_741_824,
            quality: { name: "Bluray-1080p", resolution: 1080, source: "bluray" },
            cf_score: 25,
            cutoff_not_met: false,
            release_langs: [],
            audio: [
              { raw: "eng", lang: "eng" },
              { raw: "und", lang: null },
            ],
            embedded_subs: [],
            external_subs: [
              { path: "Movie.1.de.forced.srt", lang: "deu", forced: true, sdh: false },
            ],
          },
          trace: {
            accept: "fail",
            alternatives: [
              {
                result: "fail",
                clauses: [
                  {
                    clause: "audio",
                    mode: "any_of",
                    result: "fail",
                    langs: [{ want: "deu", result: "fail" }],
                  },
                ],
              },
              {
                result: "fail",
                clauses: [
                  {
                    clause: "audio",
                    mode: "any_of",
                    result: "pass",
                    langs: [{ want: "$original=eng", result: "pass", via: "track eng" }],
                  },
                  {
                    clause: "subtitles",
                    mode: "any_of",
                    result: "fail",
                    langs: [{ want: "deu", result: "fail" }],
                  },
                ],
              },
            ],
          },
        },
      },
    });
    renderFindings("/findings?item=1");
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    expect(await within(dialog).findByText("Alternative 2:")).toBeTruthy();
    expect(within(dialog).getByText("Original language (eng)", { exact: false })).toBeTruthy();
    expect(within(dialog).getByText("(track eng)", { exact: false })).toBeTruthy();
    expect(within(dialog).getByText("undetermined")).toBeTruthy();
    expect(within(dialog).getByText("Forced")).toBeTruthy();
    expect(within(dialog).getByText("Turn on Import Extra Files.")).toBeTruthy();
    expect(within(dialog).getByText("Blocked").getAttribute("title")).toBe(
      "Extra files are not imported",
    );
    // Where the item lives and what it is judged against are one click away.
    const target = within(dialog).getByRole("link", { name: "German household" });
    expect(target.getAttribute("href")).toBe("/targets/1");
    const inst = within(dialog).getByRole("link", { name: item(1).instance_name });
    expect(inst.getAttribute("href")).toBe(`/instances/${item(1).instance_id}`);
    const poster = within(dialog).getByRole("img", { name: "Poster for Movie 1 (2020)" });
    fireEvent.error(poster);
    expect(within(dialog).getByRole("img", { name: "No poster for Movie 1 (2020)" })).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Close details" }));
    await waitFor(() => expect(currentLocation()).toBe("/findings"));
  });
  it("marks the drawer's Ignore busy, not Hunt now, while an ignore runs", async () => {
    server({
      "GET /items/{id}": { status: 200, body: DETAIL },
      "POST /items/actions": { status: 200, body: { affected: 1 } },
    });
    const held = holdRequests((req) => req.method === "POST");
    renderFindings("/findings?item=1");
    const drawer = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    fireEvent.click(await within(drawer).findByRole("button", { name: "Ignore…" }));
    const confirm = await screen.findByRole("dialog", { name: "Ignore 1 item" });
    fireEvent.click(within(confirm).getByRole("button", { name: "Ignore" }));
    await waitFor(() => expect(held.requests.some((r) => r.method === "POST")).toBe(true));
    // Chrome's second Escape, which the page cannot refuse.
    fireEvent(confirm, new Event("cancel", { cancelable: false }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Ignore 1 item" })).toBeNull());
    const ignore = within(drawer).getByRole("button", { name: "Ignore…" });
    expect(ignore.getAttribute("aria-busy")).toBe("true");
    const hunt = within(drawer).getByRole("button", { name: "Hunt now" });
    expect(hunt.getAttribute("aria-busy")).toBeNull();
    held.release();
    expect(await within(drawer).findByText("Item ignored.")).toBeTruthy();
  });

  it("leaves no history entry behind when the drawer opened from the list closes", async () => {
    server({ "GET /items/{id}": { status: 200, body: DETAIL } });
    renderFindings("/findings", ["/activity"]);
    await grid();
    fireEvent.click(screen.getByRole("link", { name: "Movie 1 (2020)" }));
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Close details" }));
    await waitFor(() => expect(currentLocation()).toBe("/findings"));
    fireEvent.click(screen.getByRole("button", { name: "Browser back" }));
    await waitFor(() => expect(currentLocation()).toBe("/activity"));
  });

  it("returns to the linking page on Back after closing a linked drawer", async () => {
    server({ "GET /items/{id}": { status: 200, body: DETAIL } });
    renderFindings("/findings?item=1", ["/activity"]);
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Close details" }));
    await waitFor(() => expect(currentLocation()).toBe("/findings"));
    expect(screen.queryByRole("dialog")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Browser back" }));
    await waitFor(() => expect(currentLocation()).toBe("/activity"));
  });

  it("still closes the drawer with Back when a search settled after it opened", async () => {
    server({ "GET /items/{id}": { status: 200, body: DETAIL } });
    renderFindings("/findings", ["/activity"]);
    await grid();
    fireEvent.change(screen.getByLabelText("Search titles"), { target: { value: "Movie" } });
    fireEvent.click(screen.getByRole("link", { name: "Movie 1 (2020)" }));
    await waitFor(() => expect(currentLocation()).toBe("/findings?item=1&q=Movie"));
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Close details" }));
    // Back to the list as it was when the item opened, and no entry left behind.
    await waitFor(() => expect(currentLocation()).toBe("/findings"));
    fireEvent.click(screen.getByRole("button", { name: "Browser back" }));
    await waitFor(() => expect(currentLocation()).toBe("/activity"));
  });

  it("gives focus to the grid's current row once the item it opened from left the list", async () => {
    let ignored = false;
    server({
      "GET /items": () => ({
        status: 200,
        body: { items: ignored ? ITEMS.filter((i) => i.id !== 2) : ITEMS, next_cursor: null },
      }),
      "GET /items/{id}": { status: 200, body: { ...DETAIL, item: item(2) } },
      "POST /items/actions": () => {
        ignored = true;
        return { status: 200, body: { affected: 1 } };
      },
    });
    // Ignored items leave a list of violations. The shell's #main is where Dialog hands focus
    // when the row it opened from is gone; the page takes it back from there.
    renderPage(
      <main id="main" tabIndex={-1}>
        <FindingsPage />
      </main>,
      { path: "/findings?status=violation", route: "/findings" },
    );
    const g = await grid();
    rowFor("Movie 2 (2020)").focus();
    fireEvent.keyDown(g, { key: "Enter" });
    const drawer = await screen.findByRole("dialog", { name: "Movie 2 (2020)" });
    fireEvent.click(await within(drawer).findByRole("button", { name: "Ignore…" }));
    const confirm = await screen.findByRole("dialog", { name: "Ignore 1 item" });
    fireEvent.click(within(confirm).getByRole("button", { name: "Ignore" }));
    expect(await within(drawer).findByText("Item ignored.")).toBeTruthy();
    // The row the drawer opened from goes with the refreshed list.
    await waitFor(() => expect(screen.queryByRole("link", { name: "Movie 2 (2020)" })).toBeNull());
    fireEvent.click(within(drawer).getByRole("button", { name: "Close details" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(rowFor("Movie 3 (2020)")));
  });

  it("does not claim a hunt was queued when the server skipped the item", async () => {
    server({
      "GET /items/{id}": { status: 200, body: DETAIL },
      "POST /items/actions": { status: 200, body: { affected: 0 } },
    });
    renderFindings("/findings?item=1");
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Hunt now" }));
    expect(
      await within(dialog).findByText(
        "1 item skipped: ignored, or a search for it is still running.",
      ),
    ).toBeTruthy();
    expect(within(dialog).queryByText(/Hunt queued/)).toBeNull();
  });

  it("does not blame a running search when a reset found nothing to reset", async () => {
    server({
      "GET /items/{id}": { status: 200, body: DETAIL },
      "POST /items/actions": { status: 200, body: { affected: 0 } },
    });
    renderFindings("/findings?item=1");
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Reset" }));
    expect(
      await within(dialog).findByText(
        "1 item had nothing to reset or is being searched right now.",
      ),
    ).toBeTruthy();
    expect(within(dialog).queryByText("Item reset.")).toBeNull();
  });

  it("says in words why an item is skipped and which languages a rule wants", async () => {
    server({
      "GET /languages": {
        status: 200,
        body: [
          { code: "deu", name: "German" },
          { code: "eng", name: "English" },
        ],
      },
      "GET /items/{id}": {
        status: 200,
        body: {
          ...DETAIL,
          target: null,
          trace: {
            excluded: "no_target",
            alternatives: [
              {
                result: "pass",
                clauses: [
                  {
                    clause: "audio",
                    mode: "any_of",
                    result: "pass",
                    langs: [
                      { want: "deu", result: "fail" },
                      { want: "$original=eng", result: "pass" },
                      { want: "$original", result: "unknown" },
                    ],
                  },
                ],
              },
            ],
          },
        },
      },
    });
    renderFindings("/findings?item=1");
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    const reason = await within(dialog).findByText("its instance has no target for it");
    expect(reason.parentElement?.textContent).toBe(
      "Skipped because: its instance has no target for it",
    );
    expect(within(dialog).queryByText("no_target")).toBeNull();
    const alternative = within(dialog).getByText("Alternative 1:").closest("li");
    await waitFor(() => expect(alternative?.textContent).toContain("Original language (English)"));
    expect(alternative?.textContent).toContain("German");
    expect(alternative?.textContent).not.toContain("$original");
  });

  it("shows an item ignored forever as such instead of crashing", async () => {
    server({
      "GET /items/{id}": {
        status: 200,
        body: {
          item: item(1, { status: "ignored" }),
          original_language: { code: "eng", name: "English", raw: "English" },
          target: { id: 1, name: "German household" },
          fix: null,
          warnings: [],
          tags: [],
          // The server's "forever": i64::MAX / 2 seconds, far past what a Date holds.
          hunt: { state: "idle", attempts: 0, ignored_until: 4.611686018427388e18 },
          release_check: { running: false, error: null, last: null },
          file: null,
          trace: { accept: "fail", alternatives: [] },
        },
      },
    });
    renderFindings("/findings?item=1");
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    const until = await within(dialog).findByText("Ignored until");
    expect(until.nextElementSibling?.textContent).toBe("forever");
    const hunt = within(dialog).getByRole<HTMLButtonElement>("button", { name: "Hunt now" });
    expect(hunt.disabled).toBe(true);
    expect(hunt.title).toBe("Unignore it first.");
  });
  it("explains a file kept on a fallback alternative while the hunt continues", async () => {
    server({
      "GET /items/{id}": {
        status: 200,
        body: {
          item: item(1, { kinds: ["audio"] }),
          original_language: { code: "eng", name: "English", raw: "English" },
          target: { id: 1, name: "German household" },
          fix: null,
          warnings: [],
          tags: [],
          hunt: { state: "idle", attempts: 0 },
          release_check: { running: false, error: null, last: null },
          file: null,
          trace: { accept: "pass", alternatives: [], upgrade_until: 1, preferred: "fail" },
        },
      },
    });
    renderFindings("/findings?item=1");
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    const line = await within(dialog).findByText(/Hunting until alternative 1/);
    expect(line.textContent).toMatch(/passes:.*Fail/);
  });

  it("says why an upgrade loop is no longer searched, and when it is again", async () => {
    const at = 1_790_000_000;
    const api = server({
      "DELETE /group-blocks/{id}": { status: 204 },
      "GET /items/{id}": {
        status: 200,
        body: {
          ...DETAIL,
          item: item(1, { kinds: ["audio"], hunt_state: "looping" }),
          hunt: { state: "looping", attempts: 2 },
          upgrade_loop: {
            imports: 2,
            threshold: 2,
            looped_at: at,
            retry_at: at + 60 * 86_400,
            summary:
              "2 imports did not fix it: each still lacked German audio (the files had French audio), all from the group FLUX, all via NZBdemo.",
            advice:
              "Releases from FLUX keep arriving without German audio: give the group a negative score.",
            grabs: [
              {
                release: "Movie.2020.German.DL.1080p.WEB.x264-FLUX",
                release_group: "FLUX",
                indexer: "NZBdemo",
                grabbed_at: at - 600,
                imported_at: at,
                kinds: ["audio"],
                audio: ["fra"],
              },
            ],
            blocked: [{ id: 5, release_group: "flux", expires_at: at + 30 * 86_400 }],
          },
        },
      },
      "GET /languages": { status: 200, body: [{ code: "fra", name: "French" }] },
    });
    renderFindings("/findings?item=1");
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    const alert = await within(dialog).findByText(/No longer searched since/);
    expect(alert.textContent).toContain(`Searched again from ${formatDateTime(at + 60 * 86_400)}.`);
    expect(within(dialog).getByText(/all from the group FLUX/)).toBeTruthy();
    expect(within(dialog).getByText(/give the group a negative score/)).toBeTruthy();
    const imports = within(dialog).getByRole("list", { name: "Imports without a fix" });
    expect(imports.textContent).toContain("Movie.2020.German.DL.1080p.WEB.x264-FLUX");
    expect(imports.textContent).toMatch(
      /group FLUX, via NZBdemo, imported .* still lacked audio · audio: French/,
    );
    // The group the proxy leaves out for the title, and the way back.
    const out = within(dialog).getByRole("list", { name: "Groups left out" });
    expect(out.textContent).toContain(`until ${formatDateTime(at + 30 * 86_400)}`);
    fireEvent.click(within(out).getByRole("button", { name: "Allow again" }));
    await waitFor(() => expect(api.find("DELETE", "/group-blocks/5")).toHaveLength(1));
  });
});

describe("findings filters", () => {
  it("offers to add an instance when there is none", async () => {
    mockApi({
      "GET /items": { status: 200, body: { items: [], next_cursor: null } },
      "GET /items/facets": {
        status: 200,
        body: { total: 0, status: {}, kind: {}, instance: {}, blocked: 0 },
      },
      "GET /instances": { status: 200, body: [] },
      "GET /languages": { status: 200, body: [] },
    });
    renderFindings();
    const add = await screen.findByRole("link", { name: "Add an instance" });
    expect(add.getAttribute("href")).toBe("/instances?add=1");
  });

  it("sends the URL filters to /items and /items/facets", async () => {
    const api = server();
    renderFindings("/findings?status=violation&kind=audio,subtitle&audio_lacks=deu&sort=-added");
    await grid();
    const [list] = api.find("GET", "/items");
    expect(Object.fromEntries(list?.url.searchParams ?? [])).toEqual({
      status: "violation",
      kind: "audio,subtitle",
      audio_lacks: "deu",
      sort: "-added",
      limit: "100",
    });
    const [facets] = api.find("GET", "/items/facets");
    expect(facets?.url.searchParams.get("sort")).toBeNull();
    expect(screen.getByRole("button", { name: "Remove filter Problem: Subtitles" })).toBeTruthy();
  });

  it("filters by hunt state, e.g. only the exhausted items", async () => {
    const api = server();
    renderFindings();
    await grid();
    fireEvent.click(screen.getByRole("button", { name: "Hunt state" }), { detail: 1 });
    fireEvent.click(screen.getByRole("menuitemcheckbox", { name: "Given up" }));
    await waitFor(() =>
      expect(api.find("GET", "/items").at(-1)?.url.searchParams.get("hunt_state")).toBe(
        "exhausted",
      ),
    );
    expect(api.find("GET", "/items/facets").at(-1)?.url.searchParams.get("hunt_state")).toBe(
      "exhausted",
    );
    expect(currentLocation()).toBe("/findings?hunt_state=exhausted");
    expect(screen.getByRole("button", { name: "Hunt state, 1 selected" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Remove filter Hunt state: Given up" }));
    await waitFor(() => expect(currentLocation()).toBe("/findings"));
  });

  it("names how many values each filter button holds", async () => {
    server();
    renderFindings("/findings?status=violation,ok&media=movie&audio_lacks=deu");
    await grid();
    expect(screen.getByRole("button", { name: "Status, 2 selected" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Problem" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "More filters, 2 active" })).toBeTruthy();
  });

  it("starts a new sort at the top of the list", async () => {
    server();
    renderFindings();
    const before = await grid();
    before.scrollTop = 2000;
    fireEvent.change(screen.getByLabelText("Sort"), { target: { value: "-title" } });
    await waitFor(() => expect(screen.getByRole("grid", { name: "Findings" })).not.toBe(before));
    expect(screen.getByRole("grid", { name: "Findings" }).scrollTop).toBe(0);
  });

  it("announces the match count, not each page of rows loaded", async () => {
    server({
      "GET /items": (call: Call) => ({
        status: 200,
        body: call.url.searchParams.get("cursor")
          ? { items: [item(5)], next_cursor: null }
          : { items: ITEMS, next_cursor: "c2" },
      }),
      "GET /items/facets": { status: 200, body: { ...FACETS, total: 10 } },
    });
    renderFindings();
    const count = await screen.findByText("10 items match");
    expect(await screen.findByText("· 5 loaded")).toBeTruthy();
    expect(count.getAttribute("role")).toBe("status");
    expect(count.textContent).toBe("10 items match");
  });

  it("marks the previous result as stale while a new filter loads", async () => {
    server();
    const { release } = holdRequests((req) => {
      const url = new URL(req.url);
      return /\/items(\/facets)?$/.test(url.pathname) && !url.searchParams.has("kind");
    });
    renderFindings("/findings?kind=audio");
    const g = await grid();
    expect(await screen.findByText("4 items match")).toBeTruthy();
    const card = g.closest("section");
    expect(card?.getAttribute("aria-busy")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Remove filter Problem: Audio" }));
    await waitFor(() => expect(card?.getAttribute("aria-busy")).toBe("true"));
    expect(screen.getByText("Counting…")).toBeTruthy();
    release();
    await waitFor(() => expect(card?.getAttribute("aria-busy")).toBeNull());
    expect(screen.getByText("4 items match")).toBeTruthy();
  });

  it("clears the filters from an empty result, keeping the sort and the grouping", async () => {
    server({
      "GET /items": { status: 200, body: { items: [], next_cursor: null } },
      "GET /instances": { status: 200, body: [instance()] },
    });
    renderFindings("/findings?kind=audio&sort=-title&group=series");
    // The chips' button and the empty state's, which does the same.
    await waitFor(() =>
      expect(screen.getAllByRole("button", { name: "Clear filters" })).toHaveLength(2),
    );
    fireEvent.click(screen.getAllByRole("button", { name: "Clear filters" })[1] as HTMLElement);
    await waitFor(() => expect(currentLocation()).toBe("/findings?sort=-title&group=series"));
  });

  it("says nothing needs fixing rather than that no filter matches", async () => {
    server({
      "GET /items": { status: 200, body: { items: [], next_cursor: null } },
      "GET /items/facets": { status: 200, body: { ...FACETS, total: 0, status: { ok: 4 } } },
      "GET /instances": { status: 200, body: [instance()] },
    });
    renderFindings("/findings?status=violation,missing");
    expect(await screen.findByText("Nothing needs fixing")).toBeTruthy();
    expect(screen.queryByText("Nothing matches")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Show everything" }));
    await waitFor(() => expect(currentLocation()).toBe("/findings"));
  });

  it("shows no empty state for a filter whose list has not come yet", async () => {
    server({
      "GET /items": (c: { url: URL }) => ({
        status: 200,
        body: { items: c.url.searchParams.has("status") ? [] : ITEMS, next_cursor: null },
      }),
      "GET /items/facets": { status: 200, body: { ...FACETS, status: { ok: 4 } } },
      "GET /instances": { status: 200, body: [instance()] },
    });
    renderFindings("/findings?status=violation,missing");
    expect(await screen.findByText("Nothing needs fixing")).toBeTruthy();
    const { release } = holdRequests(isList);
    fireEvent.click(screen.getByRole("button", { name: "Show everything" }));
    await waitFor(() => expect(currentLocation()).toBe("/findings"));
    // Everything is still loading: the last filter's empty list says nothing of it.
    expect(screen.queryByText("No findings yet")).toBeNull();
    expect(screen.queryByText("Nothing matches")).toBeNull();
    expect(screen.queryByText("Nothing needs fixing")).toBeNull();
    release();
    await grid();
  });

  it("does not call a library nobody synced yet free of problems", async () => {
    server({
      "GET /items": { status: 200, body: { items: [], next_cursor: null } },
      "GET /items/facets": { status: 200, body: { ...FACETS, total: 0, status: {} } },
      "GET /instances": { status: 200, body: [instance()] },
    });
    renderFindings("/findings?status=violation,missing");
    expect(await screen.findByText("No findings yet")).toBeTruthy();
  });

  it("keeps saying nothing matches when another filter narrows that view", async () => {
    server({
      "GET /items": { status: 200, body: { items: [], next_cursor: null } },
      "GET /items/facets": { status: 200, body: { ...FACETS, total: 0, status: { ok: 4 } } },
      "GET /instances": { status: 200, body: [instance()] },
    });
    renderFindings("/findings?status=violation,missing&q=matrix");
    expect(await screen.findByText("Nothing matches")).toBeTruthy();
  });

  it("writes filter changes back into the URL", async () => {
    server();
    renderFindings("/findings?kind=audio");
    await grid();
    fireEvent.click(screen.getByRole("button", { name: "Remove filter Problem: Audio" }));
    await waitFor(() => expect(currentLocation()).toBe("/findings"));
    fireEvent.change(screen.getByLabelText("Sort"), { target: { value: "-title" } });
    await waitFor(() => expect(currentLocation()).toBe("/findings?sort=-title"));
    fireEvent.click(screen.getByLabelText("Group by series"));
    await waitFor(() => expect(currentLocation()).toBe("/findings?sort=-title&group=series"));
  });
});

describe("group by series", () => {
  it("adds collapsible series and season headers between episode rows", () => {
    const ep = (id: number, series: number, season: number) =>
      item(id, {
        media: "episode",
        title: `Show ${series}`,
        series_arr_id: series,
        season,
        episode: id,
      });
    const items = [ep(1, 1, 1), ep(2, 1, 1), ep(3, 1, 2), ep(4, 2, 1), item(5)];
    const types = buildEntries(items, true, new Set()).map((e) => e.type);
    expect(types).toEqual([
      "series",
      "season",
      "item",
      "item",
      "season",
      "item",
      "series",
      "season",
      "item",
      "item",
    ]);
    const collapsed = buildEntries(items, true, new Set(["s:1:1"])).map((e) => e.type);
    expect(collapsed).toEqual(["series", "series", "season", "item", "item"]);
  });

  it("keeps a shift-click range out of a collapsed series", async () => {
    const ep = (id: number, series: number) =>
      item(id, {
        media: "episode",
        title: `Show ${series}`,
        series_arr_id: series,
        season: 1,
        episode: id,
      });
    mockApi({
      "GET /items": {
        status: 200,
        body: { items: [ep(1, 1), ep(2, 2), ep(3, 2), ep(4, 3)], next_cursor: null },
      },
      "GET /items/facets": { status: 200, body: FACETS },
      "GET /instances": { status: 200, body: [] },
      "GET /languages": { status: 200, body: [] },
    });
    renderFindings("/findings?group=series");
    const table = await grid("treegrid");
    const show2 = within(table)
      .getAllByRole("row")
      .find((r) => r.getAttribute("aria-level") === "1" && r.textContent?.includes("Show 2"));
    if (!show2) throw new Error("no Show 2 header");
    fireEvent.click(show2);
    expect(show2.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(screen.getByLabelText(/^Select Show 1/));
    fireEvent.click(screen.getByLabelText(/^Select Show 3/), { shiftKey: true });
    expect(screen.getByText("2 selected")).toBeTruthy();
  });

  it("selects all shown items, not the episodes of a collapsed series", async () => {
    const ep = (id: number, series: number) =>
      item(id, {
        media: "episode",
        title: `Show ${series}`,
        series_arr_id: series,
        season: 1,
        episode: id,
      });
    mockApi({
      "GET /items": {
        status: 200,
        body: { items: [ep(1, 1), ep(2, 2), ep(3, 2), ep(4, 3)], next_cursor: null },
      },
      "GET /items/facets": { status: 200, body: FACETS },
      "GET /instances": { status: 200, body: [] },
      "GET /languages": { status: 200, body: [] },
    });
    renderFindings("/findings?group=series");
    const table = await grid("treegrid");
    const show2 = within(table)
      .getAllByRole("row")
      .find((r) => r.getAttribute("aria-level") === "1" && r.textContent?.includes("Show 2"));
    if (!show2) throw new Error("no Show 2 header");
    fireEvent.click(show2);
    const all = screen.getByLabelText<HTMLInputElement>("Select all shown items");
    fireEvent.click(all);
    // Show 2's two episodes are out of sight: a bulk Ignore or Hunt must not reach them.
    expect(screen.getByText("2 selected")).toBeTruthy();
    expect(all.checked).toBe(true);
    fireEvent.click(all);
    expect(screen.queryByText(/selected$/)).toBeNull();
  });

  it("shows each series and season once when the sort interleaves their episodes", () => {
    const ep = (id: number, series: number, season: number) =>
      item(id, { media: "episode", title: `Show ${series}`, series_arr_id: series, season });
    // Sorted by date added: series 1 and 2 and their seasons alternate.
    const items = [ep(1, 1, 1), ep(2, 2, 1), item(3), ep(4, 1, 2), ep(5, 2, 1), ep(6, 1, 1)];
    const entries = buildEntries(items, true, new Set());
    const keys = entries.map((e) => e.key);
    expect(new Set(keys).size).toBe(keys.length);
    expect(
      entries.map((e) => (e.type === "item" ? e.item.id : e.type === "series" ? e.title : e.key)),
    ).toEqual(["Show 1", "s:1:1:1", 1, 6, "s:1:1:2", 4, "Show 2", "s:1:2:1", 2, 5, 3]);
    const series = entries.filter((e) => e.type === "series");
    expect(series.map((e) => e.count)).toEqual([3, 2]);
  });
});

describe("hunting a whole season or series", () => {
  const ep = (id: number, series: number, season: number) =>
    item(id, {
      media: "episode",
      title: `Show ${series}`,
      series_arr_id: series,
      season,
      episode: id,
    });

  it("counts what the server would cover, then sends one dry run and one real request", async () => {
    const api = mockApi({
      "GET /items": {
        status: 200,
        body: { items: [ep(1, 1, 1), ep(2, 1, 1), ep(3, 1, 2)], next_cursor: null },
      },
      "GET /items/facets": { status: 200, body: FACETS },
      "GET /instances": { status: 200, body: [] },
      "GET /languages": { status: 200, body: [] },
      "POST /items/group-hunt": (call) => ({
        status: 200,
        body: (call.body as { dry_run: boolean }).dry_run
          ? { items: 12, searches: 1, queued: 0 }
          : { items: 12, searches: 1, queued: 12 },
      }),
    });
    renderFindings("/findings?group=series");
    await grid("treegrid");
    fireEvent.click(await screen.findByRole("button", { name: "Hunt season 1 of Show 1" }));
    const dialog = await screen.findByRole("alertdialog");
    // Twelve episodes, though only two are loaded.
    await within(dialog).findByText(/12 episodes of season 1 need a fix/);
    expect(within(dialog).getByText(/1 season search.*1 search unit/)).toBeTruthy();
    expect(api.find("POST", "/items/group-hunt").map((c) => c.body)).toEqual([
      { instance_id: 1, series_arr_id: 1, season: 1, dry_run: true },
    ]);
    const facets = api.find("GET", "/items/facets").length;
    fireEvent.click(within(dialog).getByRole("button", { name: "Hunt" }));
    await waitFor(() => expect(api.find("POST", "/items/group-hunt")).toHaveLength(2));
    expect(api.find("POST", "/items/group-hunt")[1]?.body).toEqual({
      instance_id: 1,
      series_arr_id: 1,
      season: 1,
      dry_run: false,
    });
    // The counts refresh as after any other item action.
    await waitFor(() => expect(api.find("GET", "/items/facets").length).toBeGreaterThan(facets));
  });

  it("offers the whole series on the series row without a season", async () => {
    const api = mockApi({
      "GET /items": { status: 200, body: { items: [ep(1, 7, 1)], next_cursor: null } },
      "GET /items/facets": { status: 200, body: FACETS },
      "GET /instances": { status: 200, body: [] },
      "GET /languages": { status: 200, body: [] },
      "POST /items/group-hunt": { status: 200, body: { items: 0, searches: 0, queued: 0 } },
    });
    renderFindings("/findings?group=series");
    await grid("treegrid");
    fireEvent.click(await screen.findByRole("button", { name: "Hunt this series of Show 7" }));
    const dialog = await screen.findByRole("alertdialog");
    await within(dialog).findByText(/No episode of this series needs a fix/);
    expect(api.find("POST", "/items/group-hunt")[0]?.body).toEqual({
      instance_id: 1,
      series_arr_id: 7,
      dry_run: true,
    });
  });
});

describe("checking several items for releases", () => {
  it("sends the selection to the bulk endpoint and tells what it did", async () => {
    const api = server({
      "POST /items/release-checks": {
        status: 202,
        body: { started: 3, fresh: 1, ineligible: 0, refused: 0 },
      },
    });
    renderFindings();
    await grid();
    fireEvent.click(await screen.findByLabelText(/^Select Movie 1/));
    fireEvent.click(screen.getByLabelText(/^Select Movie 2/));
    fireEvent.click(screen.getByRole("button", { name: "Check releases" }));
    await waitFor(() => expect(api.find("POST", "/items/release-checks")).toHaveLength(1));
    expect(api.find("POST", "/items/release-checks")[0]?.body).toEqual({ item_ids: [1, 2] });
    expect(await screen.findByText(/Checking 3 items one after the other/)).toBeTruthy();
    expect(screen.getByText(/1 item had a recent check/)).toBeTruthy();
  });
});

describe("findings quick views", () => {
  it("switches between what needs fixing, can't tell and everything, with their counts", async () => {
    server({
      "GET /items/facets": {
        status: 200,
        body: { ...FACETS, total: 9, status: { violation: 2, missing: 1, unknown: 4, ok: 2 } },
      },
    });
    renderFindings("/findings?status=violation,missing");
    const views = await screen.findByRole("group", { name: "Quick views" });
    const fix = within(views).getByRole("button", { name: /Needs fixing/ });
    await waitFor(() => expect(fix.textContent).toBe("Needs fixing3"));
    expect(fix.getAttribute("aria-pressed")).toBe("true");
    expect(within(views).getByRole("button", { name: /Can't tell/ }).textContent).toBe(
      "Can't tell4",
    );
    expect(within(views).getByRole("button", { name: /Everything/ }).textContent).toBe(
      "Everything9",
    );

    fireEvent.click(within(views).getByRole("button", { name: /Everything/ }));
    await waitFor(() => expect(currentLocation()).toBe("/findings"));
    fireEvent.click(within(views).getByRole("button", { name: /Can't tell/ }));
    await waitFor(() => expect(currentLocation()).toBe("/findings?status=unknown"));
    expect(
      within(views)
        .getByRole("button", { name: /Can't tell/ })
        .getAttribute("aria-pressed"),
    ).toBe("true");
  });
});

describe("target, series and last-searched views", () => {
  const last = (api: ReturnType<typeof server>) =>
    api.find("GET", "/items").at(-1)?.url.searchParams;

  it("filters by a target from the URL, names it, and sorts by last search", async () => {
    const api = server({
      "GET /targets": {
        status: 200,
        body: [{ id: 4, name: "German household", definition: {}, updated_at: 1, used_by: [] }],
      },
    });
    renderFindings("/findings?target=4");
    await grid();
    expect(last(api)?.get("target")).toBe("4");
    expect(api.find("GET", "/items/facets").at(-1)?.url.searchParams.get("target")).toBe("4");
    expect(await screen.findByText("Target: German household")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Sort"), { target: { value: "last_searched" } });
    await waitFor(() => expect(last(api)?.get("sort")).toBe("last_searched"));
    fireEvent.click(screen.getByRole("button", { name: "Remove filter Target: German household" }));
    await waitFor(() => expect(last(api)?.has("target")).toBe(false));
  });

  it("filters by a quality the files have, from More filters", async () => {
    const api = server({
      "GET /items/qualities": {
        status: 200,
        body: [
          { name: "WEBDL-1080p", items: 12 },
          { name: "Bluray-2160p", items: 3 },
        ],
      },
    });
    renderFindings("/findings?instance=1");
    await grid();
    expect(api.find("GET", "/items/qualities")).toHaveLength(0); // asked only once the dialog opens
    fireEvent.click(screen.getByRole("button", { name: "More filters" }));
    const dialog = await screen.findByRole("dialog", { name: "More filters" });
    const select = within(dialog).getByLabelText<HTMLSelectElement>("Quality");
    await within(dialog).findByRole("option", { name: "Bluray-2160p (3)" });
    expect(api.find("GET", "/items/qualities")[0]?.url.searchParams.get("instance")).toBe("1");
    fireEvent.change(select, { target: { value: "Bluray-2160p" } });
    await waitFor(() => expect(last(api)?.get("quality")).toBe("Bluray-2160p"));
    expect(api.find("GET", "/items/facets").at(-1)?.url.searchParams.get("quality")).toBe(
      "Bluray-2160p",
    );
    fireEvent.click(within(dialog).getByRole("button", { name: "Done" }));
    fireEvent.click(
      await screen.findByRole("button", { name: "Remove filter Quality: Bluray-2160p" }),
    );
    // The unfiltered list is cached from the start, so the address tells, not a new request.
    await waitFor(() => expect(currentLocation()).toBe("/findings?instance=1"));
  });

  it("filters by why an item is blocked, listing only the reasons that occur", async () => {
    const api = server({
      "GET /items/facets": {
        status: 200,
        body: { ...FACETS, blocked: 7, blocked_reasons: { no_dub: 5, dub_refused_quality: 2 } },
      },
    });
    renderFindings();
    await grid();
    fireEvent.click(screen.getByRole("button", { name: "More filters" }));
    const dialog = await screen.findByRole("dialog", { name: "More filters" });
    const select = within(dialog).getByLabelText<HTMLSelectElement>("Blocked");
    await within(dialog).findByRole("option", {
      name: "No release in the wanted language exists (5)",
    });
    expect(within(dialog).queryByRole("option", { name: /Upgrades disabled/ })).toBeNull();
    fireEvent.change(select, { target: { value: "dub_refused_quality" } });
    await waitFor(() => expect(last(api)?.get("blocked_reason")).toBe("dub_refused_quality"));
    expect(last(api)?.has("blocked")).toBe(false);
    fireEvent.change(select, { target: { value: "false" } });
    await waitFor(() => expect(last(api)?.get("blocked")).toBe("false"));
    expect(last(api)?.has("blocked_reason")).toBe(false);
  });

  it("keeps a quality from the URL selectable when no file has it now", async () => {
    server({ "GET /items/qualities": { status: 200, body: [] } });
    renderFindings("/findings?quality=SDTV");
    await grid();
    expect(await screen.findByText("Quality: SDTV")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "More filters, 1 active" }));
    const dialog = await screen.findByRole("dialog", { name: "More filters" });
    expect(within(dialog).getByLabelText<HTMLSelectElement>("Quality").value).toBe("SDTV");
  });

  it("marks waived items on their rows", async () => {
    server({
      "GET /items": {
        status: 200,
        body: { items: [item(1, { waived: ["audio"] }), item(2)], next_cursor: null },
      },
    });
    renderFindings();
    await grid();
    expect(within(rowFor("Movie 1 (2020)")).getByText("Waived")).toBeTruthy();
    expect(within(rowFor("Movie 2 (2020)")).queryByText("Waived")).toBeNull();
  });

  it("opens all episodes of an episode's series from the drawer", async () => {
    const ep = item(1, { media: "episode", series_arr_id: 9, season: 1, episode: 1 });
    const api = server({
      "GET /items/{id}": { status: 200, body: { ...DETAIL, item: ep, series_ignore: null } },
    });
    renderFindings("/findings?status=violation&item=1");
    const dialog = await screen.findByRole("dialog", { name: /Episode|Movie 1/ });
    fireEvent.click(within(dialog).getByRole("link", { name: "All episodes of this series" }));
    await waitFor(() => expect(last(api)?.get("series")).toBe("9"));
    expect(last(api)?.get("instance")).toBe("1");
    expect(last(api)?.has("status")).toBe(false);
    expect(screen.getByText("One series")).toBeTruthy();
  });
});
