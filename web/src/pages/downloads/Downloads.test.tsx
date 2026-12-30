import { QueryClient, useQueryClient } from "@tanstack/react-query";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useEffect } from "react";
import { useNavigate } from "react-router";
import { describe, expect, it, onTestFinished, vi } from "vitest";
import type { QueueAction, QueueEntry } from "../../api/queries";
import { useNavCounts } from "../../app/navCounts";
import { connectEvents } from "../../lib/events";
import { formatDateTime } from "../../lib/format";
import { PHONE } from "../../lib/hooks";
import { instance, SETTINGS } from "../../test/fixtures";
import { apiError, mockApi } from "../../test/mockApi";
import { installEventSource, MockEventSource } from "../../test/mockEventSource";
import { currentLocation, renderPage } from "../../test/render";
import { DownloadsPage } from "./DownloadsPage";

// Vitest blanks CSS imports and the project has no Node types, so read stylesheets from disk.
const fs = (await import(/* @vite-ignore */ `node:${"fs"}`)) as {
  readFileSync: (path: string, encoding: "utf8") => string;
};

// The schema types `detail` as an opaque object.
const detail = (o: object) => o as unknown as QueueAction["detail"];

const on = (over = {}) => instance({ settings: { ...SETTINGS, queue_mode: "propose", ...over } });

function action(id: number, over: Partial<QueueAction> = {}): QueueAction {
  return {
    id,
    instance_id: 1,
    instance_name: "Radarr",
    action: "import",
    reason: "better_download",
    title: "French.2021.German.1080p",
    state: "proposed",
    trigger: "auto",
    error: null,
    retry_at: null,
    queue_ids: [11],
    item_ids: [8],
    detail: detail({
      status: "completed",
      messages: ["Not an upgrade for existing movie file(s)."],
      files: [
        {
          name: "French.2021.German.1080p.mkv",
          quality: "Bluray-1080p",
          languages: ["German"],
          size: 5_000_000_000,
          custom_format_score: 500,
          items: ["French"],
          rejections: ["Not an upgrade for existing movie file(s)."],
          verdict: {
            decision: "better",
            improves: ["audio_language"],
            blocks: [],
            inferred: true,
          },
          skip: null,
          selected: true,
        },
        {
          name: "Sample.mkv",
          quality: "Bluray-1080p",
          languages: [],
          size: 1000,
          custom_format_score: null,
          items: [],
          rejections: ["Sample"],
          verdict: null,
          skip: "rejected_by_arr",
          selected: false,
        },
      ],
    }),
    created_at: 1_700_000_000,
    updated_at: 1_700_000_100,
    finished_at: null,
    ...over,
  };
}

function entry(id: number, over: Partial<QueueEntry> = {}): QueueEntry {
  return {
    instance_id: 1,
    instance_name: "Radarr",
    queue_id: id,
    title: `Release ${id}`,
    status: "completed",
    class: "import_wait",
    note: "no_improvement",
    arr_block: null,
    arr_message: null,
    first_seen_at: 1_700_000_000,
    last_progress_at: 1_700_000_000,
    blocked_since: 1_700_000_000,
    bytes_left: 0,
    open_action: null,
    left: false,
    no_progress: false,
    ...over,
  };
}

const renderDownloads = (path = "/downloads") =>
  renderPage(<DownloadsPage />, { path, route: "/downloads" });

/** Steps back in the router's history, as the browser's Back button does. */
function Back() {
  const navigate = useNavigate();
  return (
    <button type="button" onClick={() => void navigate(-1)}>
      Back
    </button>
  );
}

/** The live event stream on the page's own query client, as the app connects it. */
function Live() {
  const qc = useQueryClient();
  useEffect(() => connectEvents(qc, { batchMs: 1 }), [qc]);
  return null;
}

/** The data rows of the queue grid: not its header, not its "Show more" row. */
async function queueRows() {
  const grid = await screen.findByRole("treegrid", { name: "Queue entries" });
  return within(grid)
    .getAllByRole("row")
    .filter((r) => Number(r.getAttribute("aria-rowindex")) > 1 && r.hasAttribute("aria-expanded"));
}

/** Holds `method path` requests until the returned function is called. */
function hold(api: ReturnType<typeof mockApi>, method: string, path: string) {
  let release = () => {};
  const gate = new Promise<void>((r) => {
    release = r;
  });
  const answer = api.fetch.getMockImplementation();
  if (!answer) throw new Error("mockApi has no fetch implementation");
  api.fetch.mockImplementation(async (input: Request | string, init?: RequestInit) => {
    const req = input instanceof Request ? input : new Request(input, init);
    if (req.method === method && new URL(req.url).pathname.endsWith(`/api/v1${path}`)) await gate;
    return answer(req);
  });
  return () => release();
}

describe("downloads page", () => {
  it("cancels its requests once the page is left", async () => {
    const seen: Request[] = [];
    vi.stubGlobal("fetch", (r: Request) => {
      seen.push(r);
      return new Promise<Response>(() => {});
    });
    const view = renderDownloads();
    const mine = () =>
      seen.filter((r) => /\/api\/v1\/queue\/(actions|entries)$/.test(new URL(r.url).pathname));
    // The proposals, the queue and the first page of the history.
    await waitFor(() => expect(mine()).toHaveLength(3));
    expect(mine().map((r) => r.signal.aborted)).toEqual([false, false, false]);
    view.unmount();
    expect(mine().map((r) => r.signal.aborted)).toEqual([true, true, true]);
  });

  it("says it is loading while the proposals are on their way", async () => {
    vi.stubGlobal("fetch", () => new Promise<Response>(() => {}));
    renderDownloads();
    const loading = await screen.findByText("Loading downloads…");
    expect(loading.closest("[role=status]")).toBeTruthy();
  });

  it("asks which episode a name means, remembers the answer and forgets it again", async () => {
    const mismatch = action(6, {
      reason: "episode_mismatch",
      title: "[Grp] The Show S01E21",
      detail: detail({
        files: [
          {
            name: "The Show - 08.mkv",
            quality: "WEBDL-1080p",
            languages: [],
            size: 1000,
            items: ["The Show S01E08"],
            verdict: { decision: "unverifiable", improves: [], blocks: ["language_unverified"] },
            skip: "episode_mismatch",
            numbering: { name: "S01E21", item: "S01E08", known: false },
            selected: true,
          },
        ],
      }),
    });
    const kept = {
      id: 3,
      instance_id: 1,
      instance_name: "Sonarr",
      series_arr_id: 9,
      title: "The Show",
      name_season: null,
      season: 2,
      shift: -3,
      created_at: 1_700_000_000,
    };
    const api = mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) => ({
        status: 200,
        body: c.url.searchParams.get("state") === "proposed" ? [mismatch] : [],
      }),
      "GET /queue/entries": { status: 200, body: [] },
      "GET /queue/episode-offsets": () => ({
        status: 200,
        body: api.find("DELETE", "/queue/episode-offsets/3").length > 0 ? [] : [kept],
      }),
      "DELETE /queue/episode-offsets/{id}": { status: 204 },
      "POST /queue/actions/{id}/approve": { status: 200, body: mismatch },
    });
    renderDownloads();
    const list = await screen.findByRole("list", { name: "Proposed actions" });
    expect(
      within(list).getByText(/The name says S01E21; Sonarr downloaded it for S01E08/),
    ).toBeTruthy();
    // Episode 4 is the first the names count (as 1).
    expect(await screen.findByText("1 in names is S02E04")).toBeTruthy();
    fireEvent.click(within(list).getByRole("button", { name: "Approve" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Import this download?" });
    const remember = within(dialog).getByRole<HTMLInputElement>("checkbox");
    expect(remember.checked).toBe(true);
    fireEvent.click(within(dialog).getByRole("button", { name: "Import" }));
    await waitFor(() =>
      expect(
        api.find("POST", "/queue/actions/6/approve").map((c) => c.url.searchParams.get("remember")),
      ).toEqual(["true"]),
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Forget the numbering of The Show", hidden: true }),
    );
    await waitFor(() => expect(screen.queryByText("1 in names is S02E04")).toBeNull());
  });

  it("shows a proposed import with its evidence and approves it after confirmation", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) => ({
        status: 200,
        body: c.url.searchParams.get("state") === "proposed" ? [action(5)] : [],
      }),
      "GET /queue/entries": { status: 200, body: [] },
      "POST /queue/actions/{id}/approve": { status: 200, body: action(5, { state: "approved" }) },
    });
    renderDownloads();
    const list = await screen.findByRole("list", { name: "Proposed actions" });
    const card = within(list).getByText("Import a better download").closest("li") as HTMLElement;
    expect(within(card).getByText("To review")).toBeTruthy();
    expect(within(card).getByText("French.2021.German.1080p")).toBeTruthy();
    expect(within(card).getByText(/Better: has the wanted audio language/)).toBeTruthy();
    expect(within(card).getByText(/language taken from the release name/)).toBeTruthy();
    expect(
      within(card).getByText(
        "Not imported: The *arr rejected it for a reason predatarr won't override",
      ),
    ).toBeTruthy();
    expect(within(card).getByRole("link", { name: "Open item 8" }).getAttribute("href")).toBe(
      "/findings?item=8",
    );
    // When it was proposed, relative, with the exact time in the <time>.
    expect(card.querySelector("time")?.title).toBe(formatDateTime(1_700_000_100));

    fireEvent.click(within(card).getByRole("button", { name: "Approve" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Import this download?" });
    expect(within(dialog).getByText(/replaces the file the item has now/)).toBeTruthy();
    expect(api.find("POST", "/queue/actions/5/approve")).toHaveLength(0);
    fireEvent.click(within(dialog).getByRole("button", { name: "Import" }));
    await waitFor(() => expect(api.find("POST", "/queue/actions/5/approve")).toHaveLength(1));
  });

  it("says an import is the *arr's own upgrade it matched by id only", async () => {
    const own = action(6, {
      reason: "arr_upgrade",
      detail: detail({
        status: "completed",
        arr_block: "matched_by_id",
        messages: [
          "Found matching movie via grab history, but release was matched to movie by ID.",
        ],
        files: [
          {
            name: "Dual.2020.German.1080p.mkv",
            quality: "Bluray-1080p",
            languages: ["German"],
            size: 5_000_000_000,
            custom_format_score: 500,
            items: ["Dual"],
            rejections: [],
            verdict: {
              decision: "not_better",
              improves: [],
              blocks: ["current_meets_target"],
              inferred: false,
              arr_upgrade: true,
            },
            skip: null,
            selected: true,
          },
        ],
      }),
    });
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) => ({
        status: 200,
        body: c.url.searchParams.get("state") === "proposed" ? [own] : [],
      }),
      "GET /queue/entries": { status: 200, body: [] },
    });
    renderDownloads();
    const list = await screen.findByRole("list", { name: "Proposed actions" });
    const card = within(list)
      .getByText("Import the *arr's own upgrade it matched by id only")
      .closest("li") as HTMLElement;
    expect(
      within(card).getByText(/The \*arr's own upgrade: it matched the release by id only/),
    ).toBeTruthy();
    expect(within(card).queryByText(/^Better:/)).toBeNull();
  });

  it("dismisses a removal proposal and explains what removal does", async () => {
    const removal = action(7, {
      action: "remove",
      reason: "stalled",
      title: "Stuck.Release",
      item_ids: [],
      detail: detail({
        status: "downloading",
        messages: ["The download is stalled"],
        waited_secs: 90_000,
      }),
    });
    const api = mockApi({
      "GET /instances": {
        status: 200,
        body: [on({ queue_remove_from_client: true, queue_blocklist: false })],
      },
      "GET /queue/actions": (c) => ({
        status: 200,
        body: c.url.searchParams.get("state") === "proposed" ? [removal] : [],
      }),
      "GET /queue/entries": { status: 200, body: [] },
      "POST /queue/actions/{id}/dismiss": {
        status: 200,
        body: { ...removal, state: "dismissed" },
      },
    });
    renderDownloads();
    const card = (await screen.findByText("Remove a stalled download")).closest(
      "li",
    ) as HTMLElement;
    expect(within(card).getByText("The download is stalled")).toBeTruthy();
    expect(within(card).getByText(/No progress for/)).toBeTruthy();

    fireEvent.click(within(card).getByRole("button", { name: "Approve" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Remove this download?" });
    const text = dialog.textContent ?? "";
    expect(text).toContain("removed from the download client");
    expect(text).not.toContain("blocklisted");
    expect(text).toContain("Library files are not touched");
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));

    fireEvent.click(within(card).getByRole("button", { name: "Dismiss" }));
    const dismiss = await screen.findByRole("alertdialog", { name: "Dismiss this proposal?" });
    fireEvent.click(within(dismiss).getByRole("button", { name: "Dismiss" }));
    await waitFor(() => expect(api.find("POST", "/queue/actions/7/dismiss")).toHaveLength(1));
    expect(api.find("POST", "/queue/actions/7/approve")).toHaveLength(0);
  });

  it("asks before dismissing, and names how to take it back", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) => ({
        status: 200,
        body: c.url.searchParams.get("state") === "proposed" ? [action(5)] : [],
      }),
      "GET /queue/entries": { status: 200, body: [] },
      "POST /queue/actions/{id}/dismiss": { status: 200, body: action(5, { state: "dismissed" }) },
    });
    renderDownloads();
    const card = (await screen.findByText("Import a better download")).closest("li") as HTMLElement;

    fireEvent.click(within(card).getByRole("button", { name: "Dismiss" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Dismiss this proposal?" });
    expect(dialog.textContent).toContain("will not propose this download again");
    // Past actions offer Undo dismissal, so the dialog does not call it final.
    expect(dialog.textContent).not.toContain("cannot be undone");
    expect(dialog.textContent).toContain("Undo dismissal under Past actions");
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(api.find("POST", "/queue/actions/5/dismiss")).toHaveLength(0);

    fireEvent.click(within(card).getByRole("button", { name: "Dismiss" }));
    const again = await screen.findByRole("alertdialog", { name: "Dismiss this proposal?" });
    fireEvent.click(within(again).getByRole("button", { name: "Dismiss" }));
    await waitFor(() => expect(api.find("POST", "/queue/actions/5/dismiss")).toHaveLength(1));
  });

  it("locks the row's actions while a decision is in flight", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) => ({
        status: 200,
        body: c.url.searchParams.get("state") === "proposed" ? [action(5)] : [],
      }),
      "GET /queue/entries": { status: 200, body: [] },
      "POST /queue/actions/{id}/dismiss": { status: 200, body: action(5, { state: "dismissed" }) },
    });
    const release = hold(api, "POST", "/queue/actions/5/dismiss");
    renderDownloads();
    const card = (await screen.findByText("Import a better download")).closest("li") as HTMLElement;
    const approve = within(card).getByRole("button", { name: "Approve" }) as HTMLButtonElement;
    const dismiss = within(card).getByRole("button", { name: "Dismiss" }) as HTMLButtonElement;

    fireEvent.click(dismiss);
    const dialog = await screen.findByRole("alertdialog", { name: "Dismiss this proposal?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Dismiss" }));
    await waitFor(() => expect(approve.disabled).toBe(true));
    // The decision in flight keeps its button focusable but inert, like any busy button.
    expect(dismiss.getAttribute("aria-disabled")).toBe("true");

    release();
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(api.find("POST", "/queue/actions/5/dismiss")).toHaveLength(1);
  });

  it("takes a decided proposal off the list without reloading the queue", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) => ({
        status: 200,
        body:
          c.url.searchParams.get("state") === "proposed"
            ? [action(5), action(6, { title: "Other.Release" })]
            : [],
      }),
      "GET /queue/entries": { status: 200, body: [entry(1)] },
      "POST /queue/actions/{id}/dismiss": { status: 200, body: action(5, { state: "dismissed" }) },
    });
    renderDownloads();
    const list = await screen.findByRole("list", { name: "Proposed actions" });
    await queueRows();
    const proposedLoads = () =>
      api
        .find("GET", "/queue/actions")
        .filter((c) => c.url.searchParams.get("state") === "proposed");
    const historyLoads = () =>
      api
        .find("GET", "/queue/actions")
        .filter((c) => c.url.searchParams.get("state") !== "proposed");
    const before = {
      proposed: proposedLoads().length,
      history: historyLoads().length,
      entries: api.find("GET", "/queue/entries").length,
    };
    const card = within(list).getByText("French.2021.German.1080p").closest("li") as HTMLElement;
    fireEvent.click(within(card).getByRole("button", { name: "Dismiss" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Dismiss this proposal?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Dismiss" }));

    await waitFor(() => expect(within(list).queryByText("French.2021.German.1080p")).toBeNull());
    expect(within(list).getByText("Other.Release")).toBeTruthy();
    // Without live updates the history is reloaded to show the decision; nothing else is.
    await waitFor(() => expect(historyLoads()).toHaveLength(before.history + 1));
    expect(proposedLoads()).toHaveLength(before.proposed);
    expect(api.find("GET", "/queue/entries")).toHaveLength(before.entries);
  });

  it("says what was decided and keeps focus on the proposals once the card has gone", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) => ({
        status: 200,
        body:
          c.url.searchParams.get("state") === "proposed"
            ? [action(5), action(6, { title: "Other.Release" })]
            : [],
      }),
      "GET /queue/entries": { status: 200, body: [] },
      "POST /queue/actions/{id}/approve": { status: 200, body: action(5, { state: "approved" }) },
      "POST /queue/actions/{id}/dismiss": { status: 200, body: action(6, { state: "dismissed" }) },
    });
    renderDownloads();
    const list = await screen.findByRole("list", { name: "Proposed actions" });
    // In place, and empty, before anything is decided.
    const status = screen
      .getAllByRole("status")
      .find((el) => el.textContent === "" && !el.closest("[role=toolbar]")) as HTMLElement;
    expect(status).toBeTruthy();
    const card = within(list).getByText("French.2021.German.1080p").closest("li") as HTMLElement;
    fireEvent.click(within(card).getByRole("button", { name: "Approve" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Import this download?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Import" }));

    await waitFor(() => expect(card.isConnected).toBe(false));
    const heading = screen.getByRole("heading", { name: "To review" });
    await waitFor(() => expect(document.activeElement).toBe(heading));
    // And it stays there once the closed dialog has handed focus on.
    await act(() => new Promise((r) => setTimeout(r, 20)));
    expect(document.activeElement).toBe(heading);
    expect(status.textContent).toBe(
      "Approved “French.2021.German.1080p”; it runs in a moment, and Past actions below show how it went.",
    );

    fireEvent.click(within(list).getByRole("button", { name: "Dismiss" }));
    const dismiss = await screen.findByRole("alertdialog", { name: "Dismiss this proposal?" });
    fireEvent.click(within(dismiss).getByRole("button", { name: "Dismiss" }));
    await waitFor(() => expect(status.textContent).toBe("Dismissed “Other.Release”."));
    expect(screen.queryByRole("heading", { name: "To review" })).toBeNull();
  });

  it("leaves the reload after a decision to the server's event while live", async () => {
    installEventSource();
    const api = mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) => ({
        status: 200,
        body: c.url.searchParams.get("state") === "proposed" ? [action(5)] : [],
      }),
      "GET /queue/entries": { status: 200, body: [] },
      "POST /queue/actions/{id}/dismiss": { status: 200, body: action(5, { state: "dismissed" }) },
    });
    renderPage(
      <>
        <Live />
        <DownloadsPage />
      </>,
      { path: "/downloads", route: "/downloads" },
    );
    act(() => MockEventSource.latest().open());
    const card = (await screen.findByText("Import a better download")).closest("li") as HTMLElement;
    const loads = api.find("GET", "/queue/actions").length;
    fireEvent.click(within(card).getByRole("button", { name: "Dismiss" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Dismiss this proposal?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Dismiss" }));
    await waitFor(() =>
      expect(screen.queryByRole("list", { name: "Proposed actions" })).toBeNull(),
    );
    await act(() => new Promise((r) => setTimeout(r, 50)));
    expect(api.find("GET", "/queue/actions")).toHaveLength(loads);

    act(() => MockEventSource.latest().emit("queue.updated", { instance_id: 1 }));
    await waitFor(() => expect(api.find("GET", "/queue/actions").length).toBeGreaterThan(loads));
  });

  it("keeps a decided proposal off the list when an older reload lands after it", async () => {
    installEventSource();
    let approved = false;
    const api = mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) => ({
        status: 200,
        body: c.url.searchParams.get("state") === "proposed" && !approved ? [action(5)] : [],
      }),
      "GET /queue/entries": { status: 200, body: [] },
      "POST /queue/actions/{id}/approve": () => {
        approved = true;
        return { status: 200, body: action(5, { state: "approved" }) };
      },
    });
    renderPage(
      <>
        <Live />
        <DownloadsPage />
      </>,
      { path: "/downloads", route: "/downloads" },
    );
    act(() => MockEventSource.latest().open());
    const card = (await screen.findByText("Import a better download")).closest("li") as HTMLElement;
    const proposedLoads = () =>
      api
        .find("GET", "/queue/actions")
        .filter((c) => c.url.searchParams.get("state") === "proposed");
    const before = proposedLoads().length;
    // From here on the server answers a reload of the proposals at once, but the answer
    // arrives only on release().
    let release = () => {};
    const gate = new Promise<void>((r) => (release = r));
    const answer = api.fetch.getMockImplementation();
    if (!answer) throw new Error("mockApi has no fetch implementation");
    api.fetch.mockImplementation(async (input: Request | string, init?: RequestInit) => {
      const req = input instanceof Request ? input : new Request(input, init);
      const res = await answer(req);
      if (new URL(req.url).searchParams.get("state") === "proposed") await gate;
      return res;
    });
    // Another instance's scan, say, reloads the proposals just before the approval.
    act(() => MockEventSource.latest().emit("queue.updated", { instance_id: 2 }));
    await waitFor(() => expect(proposedLoads().length).toBeGreaterThan(before));

    fireEvent.click(within(card).getByRole("button", { name: "Approve" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Import this download?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Import" }));
    await waitFor(() =>
      expect(screen.queryByRole("list", { name: "Proposed actions" })).toBeNull(),
    );
    release();
    await act(() => new Promise((r) => setTimeout(r, 50)));
    expect(screen.queryByRole("list", { name: "Proposed actions" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Approve" })).toBeNull();
  });

  it("reloads the proposals when a decision finds one gone stale", async () => {
    let stale = false;
    const api = mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) => ({
        status: 200,
        body: c.url.searchParams.get("state") === "proposed" && !stale ? [action(5)] : [],
      }),
      "GET /queue/entries": { status: 200, body: [] },
      "POST /queue/actions/{id}/approve": () => {
        stale = true;
        return {
          status: 409,
          body: apiError("not_proposed", "Only a proposed action can be approved.", "req-409"),
        };
      },
    });
    renderDownloads();
    const card = (await screen.findByText("Import a better download")).closest("li") as HTMLElement;
    const loads = api.find("GET", "/queue/actions").length;
    fireEvent.click(within(card).getByRole("button", { name: "Approve" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Import this download?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Import" }));
    await waitFor(() => expect(api.find("GET", "/queue/actions").length).toBeGreaterThan(loads));
    await waitFor(() =>
      expect(screen.queryByRole("list", { name: "Proposed actions" })).toBeNull(),
    );
    // The dialog that showed the error left with the card; the error stays on the page.
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain("Could not approve “French.2021.German.1080p”");
    expect(alert.textContent).toContain("Only a proposed action can be approved.");
    expect(within(alert).getByText("Request ID: req-409")).toBeTruthy();
  });

  it("leaves a failure the card outlives to the card, however the proposal ends later", async () => {
    installEventSource();
    let expired = false;
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) => ({
        status: 200,
        body: c.url.searchParams.get("state") === "proposed" && !expired ? [action(5)] : [],
      }),
      "GET /queue/entries": { status: 200, body: [] },
      "POST /queue/actions/{id}/approve": {
        status: 500,
        body: apiError("internal", "Something went wrong.", "req-500"),
      },
    });
    renderPage(
      <>
        <Live />
        <DownloadsPage />
      </>,
      { path: "/downloads", route: "/downloads" },
    );
    act(() => MockEventSource.latest().open());
    const card = (await screen.findByText("Import a better download")).closest("li") as HTMLElement;
    fireEvent.click(within(card).getByRole("button", { name: "Approve" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Import this download?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Import" }));
    // Still proposed: the dialog says why, and the card once the dialog is closed.
    expect(await within(dialog).findByText("Request ID: req-500")).toBeTruthy();
    await act(() => new Promise((r) => setTimeout(r, 50)));
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(within(card).getByText("Request ID: req-500")).toBeTruthy();

    // Later the proposal expires, for a reason of its own.
    expired = true;
    act(() => MockEventSource.latest().emit("queue.updated", { instance_id: 1 }));
    await waitFor(() =>
      expect(screen.queryByRole("list", { name: "Proposed actions" })).toBeNull(),
    );
    await act(() => new Promise((r) => setTimeout(r, 50)));
    expect(screen.queryByText(/Could not approve/)).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("lists what waits in the queue and the history, and filters by instance", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [on(), instance({ id: 2, name: "Sonarr" })] },
      "GET /queue/actions": (c) => ({
        status: 200,
        body:
          c.url.searchParams.get("state") === "proposed"
            ? []
            : [
                action(3, { state: "done", trigger: "manual" }),
                action(2, { state: "expired", error: "no_longer_better" }),
                action(4, {
                  state: "approved",
                  error: "instance_unreachable",
                  retry_at: Math.floor(Date.now() / 1000) + 600,
                }),
              ],
      }),
      "GET /queue/entries": {
        status: 200,
        body: [
          entry(1),
          entry(2, { class: "healthy", status: "downloading", note: null }),
          entry(3, { class: "stalled", status: "downloading", note: null }),
        ],
      },
    });
    renderDownloads("/downloads?instance=2");
    expect(await queueRows()).toHaveLength(2);
    const queue = screen.getByRole("treegrid", { name: "Queue entries" });
    expect(within(queue).getByText("Waiting for import")).toBeTruthy();
    expect(within(queue).getByText("Not better than the current file")).toBeTruthy();
    expect(within(queue).getByText("Stalled")).toBeTruthy();
    expect(queue.querySelector("time")?.title).toBe(formatDateTime(1_700_000_000));
    expect(screen.getByText(/1 more downloading normally\./)).toBeTruthy();

    const past = await screen.findByRole("list", { name: "Past actions" });
    expect(within(past).getByText("Done")).toBeTruthy();
    expect(within(past).getByText("Approved by you")).toBeTruthy();
    expect(within(past).getByText("No longer applies")).toBeTruthy();
    // Nobody ran the expired action, so it does not say who did.
    expect(within(past).queryByText("Automatic")).toBeNull();
    expect(
      within(past).getByText("Result: The download no longer beats the current file"),
    ).toBeTruthy();
    expect(
      within(past).getByText(/^Could not reach the instance\. Next try/).textContent,
    ).toContain("in 10 min");

    const proposedCall = api
      .find("GET", "/queue/actions")
      .find((c) => c.url.searchParams.get("state") === "proposed");
    expect(proposedCall?.url.searchParams.get("instance")).toBe("2");
    fireEvent.change(screen.getByLabelText("Instance"), { target: { value: "" } });
    await waitFor(() => expect(currentLocation()).toBe("/downloads"));
  });

  it("shows why the *arr holds a download back, line by line", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": {
        status: 200,
        body: [
          entry(1, {
            arr_block: "not_upgrade",
            arr_message:
              "Not a Custom Format upgrade for existing episode file(s).\nExisting file meets cutoff",
          }),
          entry(2, {
            arr_block: "matched_by_id",
            arr_message:
              "Found matching series via grab history, but release was matched to series by ID.",
            note: null,
          }),
        ],
      },
    });
    renderDownloads();
    const rows = await queueRows();
    expect(rows).toHaveLength(2);
    const [cf, byId] = rows as [HTMLElement, HTMLElement];
    expect(within(cf).getByText("The *arr says it is no upgrade")).toBeTruthy();
    // The *arr's own lines open below the row.
    expect(within(cf).queryByRole("list", { name: "What the *arr says" })).toBeNull();
    fireEvent.click(within(cf).getByText("Release 1"));
    expect(cf.getAttribute("aria-expanded")).toBe("true");
    const said = within(cf).getByRole("list", { name: "What the *arr says" });
    expect(
      within(said)
        .getAllByRole("listitem")
        .map((li) => li.textContent),
    ).toEqual([
      "Not a Custom Format upgrade for existing episode file(s).",
      "Existing file meets cutoff",
    ]);
    expect(
      within(byId).getByText("Matched by id only: the *arr wants a manual import"),
    ).toBeTruthy();
  });

  it("leaves blank lines and the names the card shows out of the *arr's lines", async () => {
    const title = "Show.S01E01.German.Subbed.1080p.WEB-GROUP";
    const cf =
      "Not a Custom Format upgrade for existing episode file(s). New: [] (0) do not improve on Existing: [English] (100)";
    // As older scans stored a Sonarr answer: an empty error, the line, the release it is filed under.
    const stored = action(4, {
      action: "remove",
      reason: "not_upgrade",
      title,
      detail: detail({
        status: "completed",
        messages: ["", cf, title, ` ${cf}`],
        files: [],
      }),
    });
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) => ({
        status: 200,
        body: c.url.searchParams.get("state") === "proposed" ? [stored] : [],
      }),
      "GET /queue/entries": { status: 200, body: [] },
    });
    renderDownloads();
    const said = await screen.findByRole("list", { name: "What the *arr says" });
    expect(
      within(said)
        .getAllByRole("listitem")
        .map((li) => li.textContent),
    ).toEqual([cf]);
    expect(screen.getAllByText(title)).toHaveLength(1);
  });

  it("says so when queue automation is off everywhere", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [instance()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": { status: 200, body: [] },
    });
    renderDownloads();
    expect(await screen.findByText("The download manager is off")).toBeTruthy();
    expect(screen.queryByText("Nothing to do")).toBeNull();
  });

  it("links the off notice to the settings of the only instance, else to Instances", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [instance()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": { status: 200, body: [] },
    });
    const one = renderDownloads();
    const link = await screen.findByRole("link", { name: "settings of Radarr" });
    expect(link.getAttribute("href")).toBe("/instances/1?tab=settings");
    one.unmount();

    mockApi({
      "GET /instances": {
        status: 200,
        body: [instance(), instance({ id: 2, kind: "sonarr", name: "Sonarr" })],
      },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": { status: 200, body: [] },
    });
    renderDownloads();
    await screen.findByText("The download manager is off");
    expect(screen.getByRole("link", { name: "Instances" }).getAttribute("href")).toBe("/instances");
  });

  it("says automation is off for the chosen instance even when another has it on", async () => {
    mockApi({
      "GET /instances": {
        status: 200,
        body: [on(), instance({ id: 2, kind: "sonarr", name: "Sonarr" })],
      },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": { status: 200, body: [] },
    });
    renderDownloads("/downloads?instance=2");
    expect(await screen.findByText("The download manager is off for Sonarr")).toBeTruthy();
    expect(screen.getByRole("link", { name: "settings of Sonarr" }).getAttribute("href")).toBe(
      "/instances/2?tab=settings",
    );
    expect(screen.queryByText("Nothing to do")).toBeNull();
    expect(screen.queryByText(/checks each queue/)).toBeNull();
  });

  it("links each instance name to its page", async () => {
    mockApi({
      "GET /instances": {
        status: 200,
        body: [on(), { ...on(), id: 2, kind: "sonarr", name: "Sonarr" }],
      },
      "GET /queue/actions": (c) => ({
        status: 200,
        body:
          c.url.searchParams.get("state") === "proposed"
            ? [action(5)]
            : [action(4, { state: "done", instance_id: 2, instance_name: "Sonarr" })],
      }),
      "GET /queue/entries": {
        status: 200,
        body: [entry(1, { instance_id: 2, instance_name: "Sonarr" })],
      },
    });
    renderDownloads();
    const proposed = await screen.findByRole("list", { name: "Proposed actions" });
    expect(within(proposed).getByRole("link", { name: "Radarr" }).getAttribute("href")).toBe(
      "/instances/1",
    );
    const queue = await screen.findByRole("treegrid", { name: "Queue entries" });
    expect(within(queue).getByRole("link", { name: "Sonarr" }).getAttribute("href")).toBe(
      "/instances/2",
    );
    const past = await screen.findByRole("list", { name: "Past actions" });
    expect(within(past).getByRole("link", { name: "Sonarr" }).getAttribute("href")).toBe(
      "/instances/2",
    );
  });

  it("shows an empty state once automation is on but nothing happened", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": { status: 200, body: [] },
    });
    renderDownloads();
    expect(await screen.findByText("Nothing to do")).toBeTruthy();
  });

  it("shows the empty state when the queue holds only healthy downloads", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": {
        status: 200,
        body: [
          entry(1, { class: "healthy", status: "downloading", note: null }),
          entry(2, { class: "healthy", status: "downloading", note: null }),
        ],
      },
    });
    renderDownloads();
    expect(await screen.findByText("Nothing to do")).toBeTruthy();
    expect(screen.getByText(/2 downloads in the queue are all downloading normally/)).toBeTruthy();
    expect(screen.queryByRole("treegrid", { name: "Queue entries" })).toBeNull();
    // Counted is not enough: they can be listed.
    fireEvent.click(screen.getByRole("button", { name: "Show them" }));
    await waitFor(() => expect(currentLocation()).toBe("/downloads?show=all"));
    expect(await queueRows()).toHaveLength(2);
  });

  it("offers the healthy downloads beside a history too", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) => ({
        status: 200,
        body: c.url.searchParams.get("state") === "proposed" ? [] : [action(3, { state: "done" })],
      }),
      "GET /queue/entries": {
        status: 200,
        body: [entry(1, { class: "healthy", status: "downloading", note: null })],
      },
    });
    renderDownloads();
    await screen.findByRole("list", { name: "Past actions" });
    expect(screen.getByText(/1 download in the queue is downloading normally/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Show them" }));
    expect(await queueRows()).toHaveLength(1);
  });

  it("scans the instances that have automation on, skipping paused and off ones", async () => {
    const api = mockApi({
      "GET /instances": {
        status: 200,
        body: [
          on(),
          instance({ id: 2, name: "Sonarr" }),
          { ...on(), id: 3, name: "Paused", paused_reason: "user" },
        ],
      },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": { status: 200, body: [] },
      "POST /instances/1/queue/scan": { status: 202, body: null },
    });
    renderDownloads();
    const button = await screen.findByRole("button", { name: "Scan now" });
    await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(button);
    expect(await screen.findByText(/^Scan started for Radarr\./)).toBeTruthy();
    expect(api.find("POST", "/instances/1/queue/scan")).toHaveLength(1);
    expect(api.find("POST", "/instances/2/queue/scan")).toHaveLength(0);
    expect(api.find("POST", "/instances/3/queue/scan")).toHaveLength(0);
  });

  it("leaves the results of Scan now to the event the scan sends", async () => {
    installEventSource();
    const api = mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": { status: 200, body: [entry(1)] },
      "POST /instances/1/queue/scan": { status: 202, body: null },
    });
    renderPage(
      <>
        <Live />
        <DownloadsPage />
      </>,
      { path: "/downloads", route: "/downloads" },
    );
    act(() => MockEventSource.latest().open());
    expect(await queueRows()).toHaveLength(1);
    const button = screen.getByRole("button", { name: "Scan now" });
    await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
    const before = api.find("GET", "/queue/entries").length;
    fireEvent.click(button);
    // The server answers 202 before it scans: a refetch now would only load the old queue.
    expect(await screen.findByText(/Scan started for Radarr/)).toBeTruthy();
    await act(() => new Promise((r) => setTimeout(r, 50)));
    expect(api.find("GET", "/queue/entries")).toHaveLength(before);

    act(() => MockEventSource.latest().emit("queue.updated", { instance_id: 1 }));
    await waitFor(() => expect(api.find("GET", "/queue/entries")).toHaveLength(before + 1));
  });

  it("leaves disabled instances out of Scan now", async () => {
    const api = mockApi({
      "GET /instances": {
        status: 200,
        body: [on(), { ...on(), id: 2, name: "Sonarr", enabled: false }],
      },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": { status: 200, body: [] },
      "POST /instances/1/queue/scan": { status: 202, body: null },
      "POST /instances/2/queue/scan": {
        status: 409,
        body: apiError("instance_paused", "Resume or enable the instance first."),
      },
    });
    renderDownloads();
    const button = await screen.findByRole("button", { name: "Scan now" });
    await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(button);
    expect(await screen.findByText(/^Scan started for Radarr\./)).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(api.find("POST", "/instances/1/queue/scan")).toHaveLength(1);
    expect(api.find("POST", "/instances/2/queue/scan")).toHaveLength(0);
  });

  it("names the instance whose scan failed and the ones that started", async () => {
    mockApi({
      "GET /instances": {
        status: 200,
        body: [on(), { ...on(), id: 2, name: "Sonarr" }, { ...on(), id: 3, name: "Anime" }],
      },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": { status: 200, body: [] },
      "POST /instances/1/queue/scan": { status: 202, body: null },
      "POST /instances/2/queue/scan": {
        status: 409,
        body: apiError("instance_paused", "Resume or enable the instance first."),
      },
      "POST /instances/3/queue/scan": { status: 202, body: null },
    });
    renderDownloads();
    const button = await screen.findByRole("button", { name: "Scan now" });
    await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(button);
    expect(await screen.findByText(/^Scan started for Radarr and Anime\./)).toBeTruthy();
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain("Could not scan Sonarr");
    expect(alert.textContent).toContain("Resume or enable the instance first.");
    expect(within(alert).getByRole("link", { name: "Sonarr" }).getAttribute("href")).toBe(
      "/instances/2",
    );
  });

  it("announces a scan in a status that is in place before it, for this filter only", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [on(), { ...on(), id: 2, name: "Sonarr" }] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": { status: 200, body: [] },
      "POST /instances/1/queue/scan": { status: 202, body: null },
      "POST /instances/2/queue/scan": {
        status: 409,
        body: apiError("instance_paused", "Resume or enable the instance first."),
      },
    });
    renderPage(
      <>
        <Back />
        <DownloadsPage />
      </>,
      { path: "/downloads", route: "/downloads" },
    );
    const toolbar = screen.getByRole("toolbar", { name: "Filters" });
    const status = within(toolbar).getByRole("status");
    expect(status.textContent).toBe("");
    const button = within(toolbar).getByRole("button", { name: "Scan now" });
    await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));

    fireEvent.click(button);
    await waitFor(() => expect(status.textContent).toMatch(/^Scan started for Radarr\./));
    expect(screen.getByRole("alert").textContent).toContain("Could not scan Sonarr");
    // Another filter, by the select or by Back, shows nothing of a scan run under this one.
    fireEvent.change(screen.getByLabelText("Instance"), { target: { value: "2" } });
    await waitFor(() => expect(currentLocation()).toBe("/downloads?instance=2"));
    expect(status.textContent).toBe("");
    expect(screen.queryByRole("alert")).toBeNull();

    fireEvent.change(screen.getByLabelText("Instance"), { target: { value: "" } });
    await waitFor(() => expect(currentLocation()).toBe("/downloads"));
    fireEvent.click(button);
    await waitFor(() => expect(status.textContent).toMatch(/^Scan started for Radarr\./));
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    await waitFor(() => expect(currentLocation()).toBe("/downloads?instance=2"));
    expect(status.textContent).toBe("");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("says why Scan now is off when every instance with automation is paused", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [{ ...on(), paused_reason: "user" }] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": { status: 200, body: [] },
    });
    const one = renderDownloads();
    expect(await screen.findByText("Nothing to scan: Radarr is paused or disabled.")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Scan now" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
    one.unmount();

    mockApi({
      "GET /instances": {
        status: 200,
        body: [
          { ...on(), paused_reason: "user" },
          { ...on(), id: 2, name: "Sonarr", enabled: false },
        ],
      },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": { status: 200, body: [] },
    });
    renderDownloads();
    expect(
      await screen.findByText(
        "Nothing to scan: every instance with the download manager on is paused or disabled.",
      ),
    ).toBeTruthy();
  });

  it("disables Scan now while automation is off", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [instance()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": { status: 200, body: [] },
    });
    renderDownloads();
    const button = await screen.findByRole("button", { name: "Scan now" });
    expect((button as HTMLButtonElement).disabled).toBe(true);
  });

  it("says when only the newest 200 proposals are shown", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) => ({
        status: 200,
        body:
          c.url.searchParams.get("state") === "proposed"
            ? Array.from({ length: 200 }, (_, i) =>
                action(200 - i, { item_ids: [], detail: detail({}) }),
              )
            : [],
      }),
      "GET /queue/entries": { status: 200, body: [] },
    });
    renderDownloads();
    const note = await screen.findByText(/Showing the newest 200 proposals/);
    expect(note.closest("section")?.getAttribute("aria-labelledby")).toBe("dl-proposed");
    const proposedCall = api
      .find("GET", "/queue/actions")
      .find((c) => c.url.searchParams.get("state") === "proposed");
    expect(proposedCall?.url.searchParams.get("limit")).toBe("200");
  });

  it("reaches the end of a long queue from the keyboard, longest waiting first", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": {
        status: 200,
        // Newest first from the API; the table turns that round.
        body: Array.from({ length: 120 }, (_, i) =>
          entry(120 - i, { first_seen_at: 1_700_000_000 + 120 - i }),
        ),
      },
    });
    // jsdom lays nothing out: without a row height every row would render at once.
    const height = vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(48);
    onTestFinished(() => height.mockRestore());
    renderDownloads();
    const [first] = (await queueRows()) as [HTMLElement];
    // The whole queue is loaded; only the rows in view are rendered.
    expect(screen.getByText("120 downloads")).toBeTruthy();
    const grid = screen.getByRole("treegrid", { name: "Queue entries" });
    expect(grid.getAttribute("aria-rowcount")).toBe("121");
    expect(within(first).getByText("Release 1")).toBeTruthy();
    expect(within(grid).queryByText("Release 120")).toBeNull();

    // jsdom cannot scroll: do what a browser does when the grid scrolls to a row.
    Object.defineProperty(grid, "scrollHeight", { configurable: true, value: 48 * 121 });
    grid.scrollTo = ((to: ScrollToOptions) => {
      Object.defineProperty(grid, "scrollTop", { configurable: true, value: to.top ?? 0 });
      fireEvent.scroll(grid);
    }) as typeof grid.scrollTo;
    first.focus();
    fireEvent.keyDown(first, { key: "End" });
    await waitFor(() =>
      expect((document.activeElement as HTMLElement).textContent).toContain("Release 120"),
    );
  });

  it("keeps the grid's tab stop when its row is scrolled far out of view", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": {
        status: 200,
        body: Array.from({ length: 120 }, (_, i) =>
          entry(120 - i, { first_seen_at: 1_700_000_000 + 120 - i }),
        ),
      },
    });
    const height = vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(48);
    onTestFinished(() => height.mockRestore());
    renderDownloads();
    await queueRows();
    const grid = screen.getByRole("treegrid", { name: "Queue entries" });
    Object.defineProperty(grid, "scrollTop", { configurable: true, value: 48 * 90 });
    fireEvent.scroll(grid);
    await waitFor(() => expect(within(grid).getByText("Release 91")).toBeTruthy());
    // Tab from the search box still lands on the row that was active, not past the grid.
    const stop = grid.querySelector<HTMLElement>('[role=row][tabindex="0"]');
    expect(stop?.textContent).toContain("Release 1");
    expect(grid.querySelectorAll('[role=row][tabindex="0"]')).toHaveLength(1);
  });

  it("keeps the active row on its download when a refresh drops rows above it", async () => {
    installEventSource();
    let queue = [entry(1), entry(2), entry(3), entry(4)];
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": () => ({ status: 200, body: queue }),
    });
    renderPage(
      <>
        <Live />
        <DownloadsPage />
      </>,
      { path: "/downloads", route: "/downloads" },
    );
    act(() => MockEventSource.latest().open());
    const rows = await queueRows();
    fireEvent.click(within(rows[2] as HTMLElement).getByText("Release 3"));
    const grid = screen.getByRole("treegrid", { name: "Queue entries" });
    expect(grid.querySelector('[role=row][tabindex="0"]')?.textContent).toContain("Release 3");

    queue = [entry(2), entry(3), entry(4)];
    act(() => MockEventSource.latest().emit("queue.updated", { instance_id: 1 }));
    await waitFor(() => expect(within(grid).queryByText("Release 1")).toBeNull());
    expect(grid.querySelector('[role=row][tabindex="0"]')?.textContent).toContain("Release 3");
  });

  it("searches the queue and filters it by state, both kept in the URL", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": {
        status: 200,
        body: [
          entry(1, { title: "Hoshizora.Ame.18.1080p" }),
          entry(2, {
            title: "Black.Clover.S02E03",
            arr_block: "not_upgrade",
            arr_message: "Not a Custom Format upgrade for existing episode file(s).",
          }),
          entry(3, { title: "Dune.2021", class: "healthy", status: "downloading", note: null }),
        ],
      },
    });
    renderDownloads();
    expect(await queueRows()).toHaveLength(2);

    // The search reaches the *arr's own message, not just the title.
    fireEvent.change(screen.getByLabelText("Search downloads"), {
      target: { value: "custom format" },
    });
    await waitFor(() => expect(currentLocation()).toBe("/downloads?q=custom+format"));
    const [hit, ...more] = (await queueRows()) as [HTMLElement, ...HTMLElement[]];
    expect(more).toHaveLength(0);
    expect(within(hit).getByText("Black.Clover.S02E03")).toBeTruthy();
    expect(screen.getByText("1 of 3 downloads match")).toBeTruthy();

    fireEvent.change(screen.getByLabelText("Search downloads"), { target: { value: "dune" } });
    expect(await screen.findByText("Nothing matches")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Clear filters" }));
    await waitFor(() => expect(currentLocation()).toBe("/downloads?show=all"));
    expect(await queueRows()).toHaveLength(3);

    fireEvent.change(screen.getByLabelText("Show"), { target: { value: "healthy" } });
    await waitFor(() => expect(currentLocation()).toBe("/downloads?show=healthy"));
    const [dune, ...rest] = (await queueRows()) as [HTMLElement, ...HTMLElement[]];
    expect(rest).toHaveLength(0);
    expect(within(dune).getByText("Dune.2021")).toBeTruthy();
  });

  it("groups the digits of the healthy count", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": {
        status: 200,
        body: [
          entry(1),
          ...Array.from({ length: 1234 }, (_, i) =>
            entry(i + 2, { class: "healthy", status: "downloading", note: null }),
          ),
        ],
      },
    });
    renderDownloads();
    expect(await screen.findByText(/^1,234 more downloading normally\./)).toBeTruthy();
  });

  it("ignores an unknown state filter in the URL", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": {
        status: 200,
        body: [entry(1), entry(2, { class: "healthy", status: "downloading", note: null })],
      },
    });
    renderDownloads("/downloads?show=<script>");
    expect(await queueRows()).toHaveLength(1);
    expect((screen.getByLabelText("Show") as HTMLSelectElement).value).toBe("attention");
  });

  it("polls the queue and the history only while the live stream is down", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    installEventSource();
    const api = mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": { status: 200, body: [entry(1)] },
    });
    const stop = connectEvents(new QueryClient(), { batchMs: 1 });
    onTestFinished(stop);
    act(() => MockEventSource.latest().open());
    renderDownloads();
    await queueRows();
    const counts = () => [
      api.find("GET", "/queue/entries").length,
      api.find("GET", "/queue/actions").length,
    ];
    const before = counts();
    // Live: queue.updated brings every change, so nothing polls.
    await act(() => vi.advanceTimersByTimeAsync(61_000));
    expect(counts()).toEqual(before);

    act(() => MockEventSource.latest().fail());
    await act(() => vi.advanceTimersByTimeAsync(61_000));
    const [entries, actions] = counts() as [number, number];
    expect(entries).toBeGreaterThan(before[0] as number);
    // The proposals and the history.
    expect(actions).toBeGreaterThanOrEqual((before[1] as number) + 2);
  });

  it("keeps what it shows when a poll fails while the stream is down", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let down = false;
    const away = { status: 502, body: apiError("unknown", "Bad gateway.", "req-away") };
    const api = mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) =>
        down
          ? away
          : {
              status: 200,
              body:
                c.url.searchParams.get("state") === "proposed"
                  ? [action(5)]
                  : [action(3, { state: "done" })],
            },
      "GET /queue/entries": () => (down ? away : { status: 200, body: [entry(1)] }),
    });
    renderDownloads();
    await screen.findByRole("list", { name: "Proposed actions" });
    await screen.findByRole("list", { name: "Past actions" });
    await queueRows();
    const loads = () => api.calls.filter((c) => c.path.startsWith("/queue/")).length;
    const before = loads();

    down = true;
    await act(() => vi.advanceTimersByTimeAsync(61_000));
    // The proposals, the queue and the history were all asked for again, and failed.
    await waitFor(() => expect(loads()).toBeGreaterThanOrEqual(before + 3));
    await act(() => vi.advanceTimersByTimeAsync(100));
    expect(screen.queryByText(/^Could not load/)).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByRole("list", { name: "Proposed actions" })).toBeTruthy();
    expect(screen.getByRole("list", { name: "Past actions" })).toBeTruthy();
    expect(await queueRows()).toHaveLength(1);
  });

  it("shows when the queue could not be loaded, with a retry", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": {
        status: 500,
        body: apiError("internal", "Something went wrong.", "req-q"),
      },
    });
    renderDownloads();
    const alert = (await screen.findByText("Could not load the queue")).closest(
      "[role=alert]",
    ) as HTMLElement;
    expect(within(alert).getByText("Request ID: req-q")).toBeTruthy();
    const before = api.find("GET", "/queue/entries").length;
    fireEvent.click(within(alert).getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(api.find("GET", "/queue/entries").length).toBe(before + 1));
  });

  it("shows when the history could not be loaded instead of claiming nothing happened", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) =>
        c.url.searchParams.get("state") === "proposed"
          ? { status: 200, body: [] }
          : { status: 500, body: apiError("internal", "Something went wrong.", "req-h") },
      "GET /queue/entries": { status: 200, body: [] },
    });
    renderDownloads();
    const alert = (await screen.findByText("Could not load past actions")).closest(
      "[role=alert]",
    ) as HTMLElement;
    expect(within(alert).getByText("Request ID: req-h")).toBeTruthy();
    expect(screen.queryByText("Nothing to do")).toBeNull();
  });

  it("shows when loading more history fails and keeps what is shown", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) => {
        const q = c.url.searchParams;
        if (q.get("state") === "proposed") return { status: 200, body: [] };
        if (q.get("before"))
          return { status: 500, body: apiError("internal", "Something went wrong.", "req-more") };
        return {
          status: 200,
          body: Array.from({ length: 50 }, (_, i) => action(100 - i, { state: "done" })),
        };
      },
      "GET /queue/entries": { status: 200, body: [] },
    });
    renderDownloads();
    fireEvent.click(await screen.findByRole("button", { name: "Load more" }));
    const section = screen
      .getByRole("list", { name: "Past actions" })
      .closest("section") as HTMLElement;
    expect((await within(section).findByRole("alert")).textContent).toContain(
      "Request ID: req-more",
    );
    expect(screen.queryByText("Could not load past actions")).toBeNull();
    expect(screen.getByRole("list", { name: "Past actions" })).toBeTruthy();
  });

  it("loads more past actions from the last one as it was shown", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) => {
        const q = c.url.searchParams;
        if (q.get("state") === "proposed") return { status: 200, body: [] };
        if (q.get("before")) return { status: 200, body: [action(1, { state: "done" })] };
        return {
          status: 200,
          body: Array.from({ length: 50 }, (_, i) =>
            action(100 - i, { state: "done", updated_at: 1_700_000_100 - i }),
          ),
        };
      },
      "GET /queue/entries": { status: 200, body: [] },
    });
    renderDownloads();
    fireEvent.click(await screen.findByRole("button", { name: "Load more" }));
    await waitFor(() =>
      expect(api.calls.some((c) => c.url.searchParams.get("before") === "51")).toBe(true),
    );
    const more = api.calls.find((c) => c.url.searchParams.get("before") === "51");
    // Its time on this page: had a scan run it since, the server would place it at the top
    // and the next page would repeat this one.
    expect(more?.url.searchParams.get("before_at")).toBe(String(1_700_000_100 - 49));
  });

  it("decides on several ticked proposals at once and tells what failed", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) => ({
        status: 200,
        body:
          c.url.searchParams.get("state") === "proposed"
            ? [
                action(5, { title: "Alpha" }),
                action(6, { title: "Beta" }),
                action(7, { title: "Gamma" }),
              ]
            : [],
      }),
      "GET /queue/entries": { status: 200, body: [] },
      "POST /queue/actions/{id}/dismiss": (c) =>
        c.path.endsWith("/6/dismiss")
          ? {
              status: 409,
              body: apiError("conflict", "Only a proposed action can be dismissed.", "req-b"),
            }
          : { status: 200, body: action(5, { state: "dismissed" }) },
    });
    renderDownloads();
    fireEvent.click(await screen.findByLabelText("Select Alpha"));
    const bar = screen.getByRole("region", { name: "Bulk actions" });
    expect(within(bar).getByText("1 selected").tagName).toBe("STRONG");
    expect(within(bar).getByRole("button", { name: "Clear selection" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Select all 3" }));
    expect(screen.getByText("3 selected")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Dismiss selected" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Dismiss 3 proposals?" });
    expect(dialog.textContent).toContain("Undo dismissal under Past actions");
    fireEvent.click(within(dialog).getByRole("button", { name: "Dismiss" }));
    await waitFor(() => expect(api.find("POST", "/queue/actions/7/dismiss")).toHaveLength(1));
    expect(api.find("POST", "/queue/actions/5/dismiss")).toHaveLength(1);
    const failed = (await screen.findByText("1 proposal could not be dismissed")).closest(
      "[role=alert]",
    ) as HTMLElement;
    expect(within(failed).getByText("Request ID: req-b")).toBeTruthy();
    expect(screen.getByText("Dismissed 2 proposals.")).toBeTruthy();
  });

  it("lets you import, remove or leave a download that has no proposal", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": {
        status: 200,
        body: [
          entry(1, { title: "Quiet", note: "language_unverified" }),
          entry(2, { title: "Proposed", open_action: "failed" }),
          entry(3, { title: "Parked", left: true }),
        ],
      },
      "POST /queue/entries/{instance}/{queue_id}/decide": { status: 200, body: null },
    });
    renderDownloads();
    // The parked download is not something that needs attention.
    expect(await queueRows()).toHaveLength(2);
    const rows = await queueRows();
    fireEvent.click(within(rows[0] as HTMLElement).getByText("Quiet"));
    fireEvent.click(await screen.findByRole("button", { name: "Import anyway" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Import this download anyway?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Import" }));
    await waitFor(() => expect(api.find("POST", "/queue/entries/1/1/decide")).toHaveLength(1));
    expect(api.find("POST", "/queue/entries/1/1/decide")[0]?.body).toEqual({ decision: "import" });
    fireEvent.click(screen.getByRole("button", { name: "Leave it" }));
    await waitFor(() => expect(api.find("POST", "/queue/entries/1/1/decide")).toHaveLength(2));
    expect(api.find("POST", "/queue/entries/1/1/decide")[1]?.body).toEqual({ decision: "leave" });
    // A download with an open proposal is decided on its card, not here.
    fireEvent.click(within(rows[1] as HTMLElement).getByText("Proposed"));
    expect(screen.getAllByRole("button", { name: "Leave it" })).toHaveLength(1);
  });

  it("keeps keys and clicks inside an open row's actions and dialogs for them", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": { status: 200, body: [entry(1, { title: "Quiet" })] },
      "POST /queue/entries/{instance}/{queue_id}/decide": { status: 200, body: null },
    });
    renderDownloads();
    const rows = await queueRows();
    const row = rows[0] as HTMLElement;
    fireEvent.click(within(row).getByText("Quiet"));
    expect(row.getAttribute("aria-expanded")).toBe("true");
    // Enter on a button in the details is the button's, not the row's.
    const leave = await screen.findByRole("button", { name: "Leave it" });
    expect(fireEvent.keyDown(leave, { key: "Enter" })).toBe(true);
    expect(row.getAttribute("aria-expanded")).toBe("true");
    // A click or a key in the confirm dialog leaves the row (and so the dialog) open.
    fireEvent.click(screen.getByRole("button", { name: "Remove" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Remove this download?" });
    fireEvent.click(within(dialog).getByText(/Library files are not touched/));
    fireEvent.keyDown(within(dialog).getByRole("button", { name: "Remove" }), { key: "Enter" });
    expect(row.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByRole("alertdialog", { name: "Remove this download?" })).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(api.find("POST", "/queue/entries/1/1/decide")).toHaveLength(1));
    expect(api.find("POST", "/queue/entries/1/1/decide")[0]?.body).toEqual({ decision: "remove" });
    // Keys on the row itself still open and close it.
    fireEvent.keyDown(row, { key: "Enter" });
    expect(row.getAttribute("aria-expanded")).toBe("false");
  });

  it("offers import and remove only while the instance can run them", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [{ ...on(), paused_reason: "manual" }] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": { status: 200, body: [entry(1, { title: "Quiet" })] },
      "POST /queue/entries/{instance}/{queue_id}/decide": { status: 200, body: null },
    });
    renderDownloads();
    const rows = await queueRows();
    fireEvent.click(within(rows[0] as HTMLElement).getByText("Quiet"));
    const importBtn = (await screen.findByRole("button", {
      name: "Import anyway",
    })) as HTMLButtonElement;
    expect(importBtn.disabled).toBe(true);
    expect((screen.getByRole("button", { name: "Remove" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect(screen.getByText(/Resume or enable Radarr to import or remove it/)).toBeTruthy();
    // Leaving it alone needs no scan, so it stays.
    fireEvent.click(screen.getByRole("button", { name: "Leave it" }));
    await waitFor(() => expect(api.find("POST", "/queue/entries/1/1/decide")).toHaveLength(1));
  });

  it("keeps downloads left alone findable, marked and out of the counts", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": {
        status: 200,
        body: [
          entry(1, { title: "Parked", class: "stalled", left: true }),
          entry(2, { title: "Flowing", class: "healthy", note: null }),
        ],
      },
    });
    renderDownloads();
    const summary = await screen.findByRole("group", { name: "Queue summary" });
    expect(within(summary).getByText(/stalled/).textContent).toContain("0");
    expect(within(summary).getByText(/left alone/).textContent).toContain("1");
    // Nothing needs attention, but the queue stays up so the parked one can be counted again.
    expect(await screen.findByText(/1 left alone/)).toBeTruthy();
    fireEvent.change(screen.getByRole("combobox", { name: "Show" }), {
      target: { value: "left" },
    });
    const rows = await queueRows();
    expect(rows).toHaveLength(1);
    expect(within(rows[0] as HTMLElement).getByText("Parked")).toBeTruthy();
    expect(within(rows[0] as HTMLElement).getByText("Left alone")).toBeTruthy();
  });

  it("takes a dismissal back from the history", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) => ({
        status: 200,
        body:
          c.url.searchParams.get("state") === "proposed" ? [] : [action(4, { state: "dismissed" })],
      }),
      "GET /queue/entries": { status: 200, body: [] },
      "POST /queue/actions/{id}/undismiss": { status: 200, body: action(4, { state: "expired" }) },
    });
    renderDownloads();
    fireEvent.click(await screen.findByRole("button", { name: "Undo dismissal" }));
    await waitFor(() => expect(api.find("POST", "/queue/actions/4/undismiss")).toHaveLength(1));
  });

  it("warns about a download that made no progress and counts it", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": {
        status: 200,
        body: [
          entry(1, {
            title: "Stuck",
            class: "healthy",
            status: "queued",
            note: null,
            bytes_left: 5e9,
            no_progress: true,
          }),
          entry(2, {
            title: "Moving",
            class: "healthy",
            status: "downloading",
            note: null,
            bytes_left: 5e9,
          }),
        ],
      },
    });
    renderDownloads();
    const rows = await queueRows();
    expect(rows).toHaveLength(1);
    expect(within(rows[0] as HTMLElement).getByText("No progress")).toBeTruthy();
    expect(within(rows[0] as HTMLElement).getByText("Made no progress for a while")).toBeTruthy();
    const summary = screen.getByRole("group", { name: "Queue summary" });
    expect(within(summary).getByText("no progress").textContent).toBe("1 no progress");
    expect(within(summary).getByText("downloading").textContent).toBe("1 downloading");
  });

  it("selects every proposal of one kind for a bulk decision", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) => ({
        status: 200,
        body:
          c.url.searchParams.get("state") === "proposed"
            ? [
                action(5, { title: "Alpha" }),
                action(6, { title: "Beta", action: "remove", reason: "failed" }),
                action(7, { title: "Gamma", action: "remove", reason: "failed" }),
              ]
            : [],
      }),
      "GET /queue/entries": { status: 200, body: [] },
      "POST /queue/actions/{id}/approve": { status: 200, body: action(6, { state: "approved" }) },
    });
    renderDownloads();
    const kinds = await screen.findByRole("group", { name: "Select by kind" });
    expect(within(kinds).getByRole("button", { name: "Better downloads (1)" })).toBeTruthy();
    fireEvent.click(within(kinds).getByRole("button", { name: "Failed (2)" }));
    expect(screen.getByText("2 selected")).toBeTruthy();
    expect((screen.getByLabelText("Select Alpha") as HTMLInputElement).checked).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Approve selected" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Approve 2 proposals?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Approve" }));
    await waitFor(() => expect(api.find("POST", "/queue/actions/7/approve")).toHaveLength(1));
    expect(api.find("POST", "/queue/actions/6/approve")).toHaveLength(1);
    expect(api.find("POST", "/queue/actions/5/approve")).toHaveLength(0);
  });

  it("keeps a bulk decision's answer when it emptied the list", async () => {
    let waiting = true;
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) => ({
        status: 200,
        body:
          c.url.searchParams.get("state") === "proposed" && waiting
            ? [action(5, { title: "Alpha" }), action(7, { title: "Beta" })]
            : [],
      }),
      "GET /queue/entries": { status: 200, body: [] },
      "POST /queue/actions/{id}/dismiss": () => {
        waiting = false;
        return { status: 200, body: action(5, { state: "dismissed" }) };
      },
    });
    renderDownloads();
    fireEvent.click(await screen.findByLabelText("Select Alpha"));
    fireEvent.click(screen.getByRole("button", { name: "Select all 2" }));
    fireEvent.click(screen.getByRole("button", { name: "Dismiss selected" }));
    const dialog = await screen.findByRole("alertdialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Dismiss" }));
    expect(await screen.findByText("Dismissed 2 proposals.")).toBeTruthy();
    await waitFor(() =>
      expect(screen.queryByRole("list", { name: "Proposed actions" })).toBeNull(),
    );
    expect(screen.getByText("Dismissed 2 proposals.")).toBeTruthy();
  });

  it("drops the filter of an instance that no longer exists", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": { status: 200, body: [] },
    });
    renderDownloads("/downloads?instance=99");
    await waitFor(() => expect(currentLocation()).toBe("/downloads"));
  });

  it("orders the queue as chosen and keeps the order in the URL", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": {
        status: 200,
        body: [
          entry(1, { title: "Zulu", first_seen_at: 1_700_000_000 }),
          entry(2, { title: "Alpha", first_seen_at: 1_700_000_500 }),
        ],
      },
    });
    renderDownloads();
    const titles = async () =>
      (await queueRows()).map((r) => within(r).getByText(/^(Zulu|Alpha)$/).textContent);
    expect(await titles()).toEqual(["Zulu", "Alpha"]);
    fireEvent.change(screen.getByLabelText("Sort"), { target: { value: "title" } });
    await waitFor(() => expect(currentLocation()).toBe("/downloads?sort=title"));
    expect(await titles()).toEqual(["Alpha", "Zulu"]);
  });

  it("summarises the queue by state", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": {
        status: 200,
        body: [entry(1), entry(2, { class: "stalled" }), entry(3, { class: "failed" })],
      },
    });
    renderDownloads();
    const summary = await screen.findByRole("group", { name: "Queue summary" });
    expect(within(summary).getByText("waiting for import").textContent).toBe(
      "1 waiting for import",
    );
    expect(within(summary).getByText(/Refreshing every minute|Live/)).toBeTruthy();
  });

  it("says when there are more proposals than the page loaded", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) => ({
        status: 200,
        body:
          c.url.searchParams.get("state") === "proposed"
            ? Array.from({ length: 200 }, (_, i) => action(i + 1, { title: `T${i}` }))
            : [],
      }),
      "GET /queue/entries": { status: 200, body: [entry(1)] },
    });
    renderDownloads();
    const summary = await screen.findByRole("group", { name: "Queue summary" });
    expect(within(summary).getByText("to review", { exact: false }).textContent).toBe(
      "200+ to review",
    );
  });

  it("shows cards where the table does not fit, numbered from 1 without a header row", async () => {
    vi.stubGlobal("matchMedia", (query: string) => ({
      matches: query === `(max-width: 1279px), ${PHONE}`,
      media: query,
      onchange: null,
      addEventListener: () => {},
      removeEventListener: () => {},
      addListener: () => {},
      removeListener: () => {},
      dispatchEvent: () => false,
    }));
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": { status: 200, body: [entry(1), entry(2)] },
    });
    renderDownloads();
    const grid = await screen.findByRole("treegrid", { name: "Queue entries" });
    await waitFor(() => expect(within(grid).getAllByRole("row")).toHaveLength(2));
    expect(grid.getAttribute("aria-rowcount")).toBe("2");
    const rows = within(grid).getAllByRole("row");
    expect(rows.map((r) => r.getAttribute("aria-rowindex"))).toEqual(["1", "2"]);
    expect(rows[0]?.textContent).toContain("Seen ");
    expect(rows[0]?.textContent).toContain("Last progress: ");
  });
});

describe("downloads stylesheet", () => {
  // jsdom lays nothing out, and a CSS module hands out a class name for any key.
  it("wraps file names and the *arr's messages anywhere, so none widens the page", () => {
    // Relative to web/, where vitest runs.
    const css = fs.readFileSync("src/pages/downloads/Downloads.module.css", "utf8");
    for (const rule of [".files", ".messages"]) {
      expect(css).toMatch(new RegExp(`\\${rule} \\{[^}]*overflow-wrap: anywhere;`));
    }
  });
});

describe("an instance that no longer exists", () => {
  it("leaves Back free: dropping it adds no history entry", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": { status: 200, body: [] },
    });
    renderPage(
      <>
        <Back />
        <DownloadsPage />
      </>,
      { path: "/downloads?instance=99", route: "*", before: ["/earlier"] },
    );
    await waitFor(() => expect(currentLocation()).toBe("/downloads"));
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    await waitFor(() => expect(currentLocation()).toBe("/earlier"));
  });
});

describe("a decision without the live stream", () => {
  it("updates the navigation's count at once", async () => {
    function Badge() {
      useNavCounts({ fetchStats: false });
      return null;
    }
    const api = mockApi({
      "GET /instances": { status: 200, body: [on()] },
      "GET /queue/actions": (c) => ({
        status: 200,
        body: c.url.searchParams.get("state") === "proposed" ? [action(5)] : [],
      }),
      "GET /queue/entries": { status: 200, body: [] },
      "GET /queue/pending": { status: 200, body: { proposed: 1, no_progress: 0 } },
      "GET /discovery/status": { status: 200, body: { counts: {} } },
      "POST /queue/actions/{id}/dismiss": { status: 200, body: action(5, { state: "dismissed" }) },
    });
    renderPage(
      <>
        <Badge />
        <DownloadsPage />
      </>,
      { path: "/downloads" },
    );
    const list = await screen.findByRole("list", { name: "Proposed actions" });
    await waitFor(() => expect(api.find("GET", "/queue/pending")).toHaveLength(1));
    fireEvent.click(within(list).getByRole("button", { name: "Dismiss" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Dismiss this proposal?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Dismiss" }));
    await waitFor(() => expect(api.find("GET", "/queue/pending").length).toBeGreaterThan(1));
  });
});
