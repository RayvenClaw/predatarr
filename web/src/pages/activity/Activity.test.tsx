import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { Hunt } from "../../api/queries";
import { instance } from "../../test/fixtures";
import { mockApi } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { ActivityPage, PAGE, parseActivity, writeActivity } from "./ActivityPage";

// The schema types `outcome` as an opaque object.
const outcome = (o: object) => o as unknown as Hunt["outcome"];

function hunt(id: number, over: Partial<Hunt> = {}): Hunt {
  return {
    id,
    instance_id: 1,
    instance_name: "Radarr",
    command: "MoviesSearch",
    trigger: "auto",
    state: "completed",
    search_units: 1,
    item_count: 1,
    items: [{ id: 10 + id, title: `Movie ${id}` }],
    created_at: 1_700_000_000,
    dispatched_at: 1_700_000_001,
    finished_at: 1_700_000_100,
    outcome: outcome({ items: 1, still_violating: 0 }),
    ...over,
  };
}

const renderActivity = (path = "/activity") =>
  renderPage(<ActivityPage />, { path, route: "/activity" });

describe("activity page", () => {
  it("lists hunts with state text, command, trigger, items and outcome", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [instance()] },
      "GET /hunts": {
        status: 200,
        body: [
          hunt(2, {
            state: "dispatch_failed",
            trigger: "manual",
            command: "SeasonSearch",
            season: 3,
            item_count: 30,
            items: [{ id: 5, title: "The Show", season: 3, episode: 1 }],
            outcome: outcome({ error: "instance_unreachable" }),
          }),
          hunt(1),
        ],
      },
    });
    renderActivity();
    const list = await screen.findByRole("list", { name: "Hunts" });
    const rows = within(list)
      .getAllByRole("listitem")
      .filter((li) => li.parentElement === list);
    expect(rows).toHaveLength(2);
    const first = rows[0] as HTMLElement;
    expect(within(first).getByText("Not sent")).toBeTruthy();
    expect(within(first).getByText("Season search · season 3")).toBeTruthy();
    expect(within(first).getByText("Manual")).toBeTruthy();
    expect(within(first).getByText("+29 more")).toBeTruthy();
    // The error code in words, not "error: instance_unreachable".
    expect(within(first).getByText("Could not reach the instance")).toBeTruthy();
    expect(within(first).getByRole("link", { name: "Radarr" }).getAttribute("href")).toBe(
      "/instances/1",
    );
    const link = within(first).getByRole("link", { name: "The Show S03E01" });
    expect(link.getAttribute("href")).toBe("/findings?item=5");
    const second = rows[1] as HTMLElement;
    expect(within(second).getByText("Completed")).toBeTruthy();
    expect(within(second).getByText("1 item checked · all fixed")).toBeTruthy();
  });

  it("keeps instance and state filters in the URL and sends them", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [instance({ id: 3, name: "Films" })] },
      "GET /hunts": { status: 200, body: [] },
    });
    renderActivity("/activity?instance=3&state=failed,bogus");
    await screen.findByText("No hunts match these filters");
    const [call] = api.find("GET", "/hunts");
    expect(call?.url.searchParams.get("instance")).toBe("3");
    expect(call?.url.searchParams.get("state")).toBe("failed");
    fireEvent.change(screen.getByLabelText("Instance"), { target: { value: "" } });
    await waitFor(() => expect(currentLocation()).toBe("/activity?state=failed"));
    fireEvent.click(screen.getByRole("button", { name: "Clear filters" }));
    await waitFor(() => expect(currentLocation()).toBe("/activity"));
  });

  it("loads older hunts with before=", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [] },
      "GET /hunts": (c) => ({
        status: 200,
        body: c.url.searchParams.get("before")
          ? [hunt(1)]
          : Array.from({ length: PAGE }, (_, i) => hunt(100 - i)),
      }),
    });
    renderActivity();
    fireEvent.click(await screen.findByRole("button", { name: "Load more" }));
    await waitFor(() => expect(api.find("GET", "/hunts")).toHaveLength(2));
    expect(api.find("GET", "/hunts")[1]?.url.searchParams.get("before")).toBe(
      String(100 - PAGE + 1),
    );
    await waitFor(() => expect(screen.queryByRole("button", { name: "Load more" })).toBeNull());
  });

  it("round-trips the filters", () => {
    const f = { instance: 2, state: ["dispatched", "failed"] };
    expect(parseActivity(writeActivity(f, new URLSearchParams("x=1")))).toEqual(f);
  });
});
