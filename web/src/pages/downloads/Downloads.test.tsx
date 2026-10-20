import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { QueueAction, QueueEntry } from "../../api/queries";
import { instance, SETTINGS } from "../../test/fixtures";
import { mockApi } from "../../test/mockApi";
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
    first_seen_at: 1_700_000_000,
    last_progress_at: 1_700_000_000,
    blocked_since: 1_700_000_000,
    bytes_left: 0,
    ...over,
  };
}

const renderDownloads = (path = "/downloads") =>
  renderPage(<DownloadsPage />, { path, route: "/downloads" });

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
    await waitFor(() => expect(api.find("POST", "/queue/actions/7/dismiss")).toHaveLength(1));
    expect(api.find("POST", "/queue/actions/7/approve")).toHaveLength(0);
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
    const queue = await screen.findByRole("list", { name: "Queue entries" });
    expect(within(queue).getAllByRole("listitem")).toHaveLength(2);
    expect(within(queue).getByText("Waiting for import")).toBeTruthy();
    expect(within(queue).getByText("Not better than the current file")).toBeTruthy();
    expect(within(queue).getByText("Stalled")).toBeTruthy();
    expect(screen.getByText("1 more downloading normally.")).toBeTruthy();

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
    expect(screen.queryByRole("list", { name: "Queue entries" })).toBeNull();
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
});
