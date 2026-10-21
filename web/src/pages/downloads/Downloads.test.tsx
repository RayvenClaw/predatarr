import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, onTestFinished, vi } from "vitest";
import type { QueueAction, QueueEntry } from "../../api/queries";
import { instance, SETTINGS } from "../../test/fixtures";
import { apiError, mockApi } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { DownloadsPage } from "./DownloadsPage";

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
    ...over,
  };
}

const renderDownloads = (path = "/downloads") =>
  renderPage(<DownloadsPage />, { path, route: "/downloads" });

/** The data rows of the queue grid: not its header, not its "Show more" row. */
async function queueRows() {
  const grid = await screen.findByRole("grid", { name: "Queue entries" });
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
    expect(within(card).getByText("Needs your decision")).toBeTruthy();
    expect(within(card).getByText("French.2021.German.1080p")).toBeTruthy();
    expect(within(card).getByText(/Better: has the wanted audio language/)).toBeTruthy();
    expect(within(card).getByText(/language taken from the release name/)).toBeTruthy();
    expect(
      within(card).getByText(
        "Not imported: The *arr rejected it for a reason predatarr won't override",
      ),
    ).toBeTruthy();
    expect(within(card).getByRole("link", { name: "Item 8" }).getAttribute("href")).toBe(
      "/findings?item=8",
    );

    fireEvent.click(within(card).getByRole("button", { name: "Approve" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Import this download?" });
    expect(within(dialog).getByText(/replaces the file the item has now/)).toBeTruthy();
    expect(api.find("POST", "/queue/actions/5/approve")).toHaveLength(0);
    fireEvent.click(within(dialog).getByRole("button", { name: "Import" }));
    await waitFor(() => expect(api.find("POST", "/queue/actions/5/approve")).toHaveLength(1));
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

  it("asks before dismissing, since predatarr never proposes that download again", async () => {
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
    expect(dialog.textContent).toContain("won't propose this download again");
    expect(dialog.textContent).toContain("can't be undone");
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(api.find("POST", "/queue/actions/5/dismiss")).toHaveLength(0);

    fireEvent.click(within(card).getByRole("button", { name: "Dismiss" }));
    const again = await screen.findByRole("alertdialog", { name: "Dismiss this proposal?" });
    fireEvent.click(within(again).getByRole("button", { name: "Dismiss" }));
    await waitFor(() => expect(api.find("POST", "/queue/actions/5/dismiss")).toHaveLength(1));
  });

  it("locks the row's actions while a decision is in flight and once it is made", async () => {
    // The proposal stays in the list until the refetch after the decision lands; here the
    // server keeps answering with it, so the row must not offer Approve again.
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

    const fetched = api.find("GET", "/queue/actions").length;
    release();
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    await waitFor(() => expect(api.find("GET", "/queue/actions").length).toBeGreaterThan(fetched));
    expect(api.find("POST", "/queue/actions/5/dismiss")).toHaveLength(1);
    expect(approve.disabled).toBe(true);
    expect(dismiss.disabled).toBe(true);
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
    const queue = screen.getByRole("grid", { name: "Queue entries" });
    expect(within(queue).getByText("Waiting for import")).toBeTruthy();
    expect(within(queue).getByText("Not better than the current file")).toBeTruthy();
    expect(within(queue).getByText("Stalled")).toBeTruthy();
    expect(screen.getByText(/1 more downloading normally\./)).toBeTruthy();

    const past = await screen.findByRole("list", { name: "Past actions" });
    expect(within(past).getByText("Done")).toBeTruthy();
    expect(within(past).getByText("Approved by you")).toBeTruthy();
    expect(within(past).getByText("No longer applies")).toBeTruthy();
    expect(
      within(past).getByText("Result: The download no longer beats the current file"),
    ).toBeTruthy();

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

  it("says so when queue automation is off everywhere", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [instance()] },
      "GET /queue/actions": { status: 200, body: [] },
      "GET /queue/entries": { status: 200, body: [] },
    });
    renderDownloads();
    expect(await screen.findByText("Queue automation is off")).toBeTruthy();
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
    await screen.findByText("Queue automation is off");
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
    expect(await screen.findByText("Queue automation is off for Sonarr")).toBeTruthy();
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
    const queue = await screen.findByRole("grid", { name: "Queue entries" });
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
    expect(screen.getByText(/2 downloads are in the queue, all downloading normally/)).toBeTruthy();
    expect(screen.queryByRole("grid", { name: "Queue entries" })).toBeNull();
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
    expect(await screen.findByRole("status")).toBeTruthy();
    expect(api.find("POST", "/instances/1/queue/scan")).toHaveLength(1);
    expect(api.find("POST", "/instances/2/queue/scan")).toHaveLength(0);
    expect(api.find("POST", "/instances/3/queue/scan")).toHaveLength(0);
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
    expect((await screen.findByRole("status")).textContent).toContain("Scan started for Radarr.");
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
    expect((await screen.findByRole("status")).textContent).toContain(
      "Scan started for Radarr and Anime.",
    );
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain("Could not scan Sonarr");
    expect(alert.textContent).toContain("Resume or enable the instance first.");
    expect(within(alert).getByRole("link", { name: "Sonarr" }).getAttribute("href")).toBe(
      "/instances/2",
    );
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

  // 200 cards take a few seconds in jsdom, so this test gets more than the default 5 s.
  it("says when only the newest 200 proposals are shown", { timeout: 20_000 }, async () => {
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
    const note = await screen.findByText(
      /Showing the newest 200 proposals/,
      {},
      { timeout: 10_000 },
    );
    expect(note.closest("section")?.getAttribute("aria-labelledby")).toBe("dl-proposed");
    const proposedCall = api
      .find("GET", "/queue/actions")
      .find((c) => c.url.searchParams.get("state") === "proposed");
    expect(proposedCall?.url.searchParams.get("limit")).toBe("200");
  });

  it("pages through a long queue, longest waiting first", async () => {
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
    // jsdom lays nothing out: without a row height every row fits and every page loads at once.
    const height = vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(48);
    onTestFinished(() => height.mockRestore());
    renderDownloads();
    await queueRows();
    expect(screen.getByText("120 downloads · 50 shown")).toBeTruthy();
    const grid = screen.getByRole("grid", { name: "Queue entries" });
    expect(within(grid).getByText("Release 1")).toBeTruthy();
    expect(within(grid).queryByText("Release 51")).toBeNull();
    // Scrolling near the end of a page brings the next one in, as on the Findings page.
    const scrollTo = (top: number) => {
      Object.defineProperty(grid, "scrollTop", { configurable: true, value: top });
      fireEvent.scroll(grid);
    };
    scrollTo(48 * 40);
    expect(await screen.findByText("120 downloads · 100 shown")).toBeTruthy();
    scrollTo(48 * 90);
    expect(await screen.findByText("120 downloads")).toBeTruthy();
    expect(within(grid).getByText("Release 91")).toBeTruthy();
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
    fireEvent.click(screen.getByRole("button", { name: "Show every download" }));
    await waitFor(() => expect(currentLocation()).toBe("/downloads?show=all"));
    expect(await queueRows()).toHaveLength(3);

    fireEvent.change(screen.getByLabelText("Show"), { target: { value: "healthy" } });
    await waitFor(() => expect(currentLocation()).toBe("/downloads?show=healthy"));
    const [dune, ...rest] = (await queueRows()) as [HTMLElement, ...HTMLElement[]];
    expect(rest).toHaveLength(0);
    expect(within(dune).getByText("Dune.2021")).toBeTruthy();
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
    const alert = (await screen.findByText("Could not load the history")).closest(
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
    expect(screen.queryByText("Could not load the history")).toBeNull();
    expect(screen.getByRole("list", { name: "Past actions" })).toBeTruthy();
  });
});
