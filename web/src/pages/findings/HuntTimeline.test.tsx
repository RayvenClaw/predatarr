import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { HuntTimeline } from "./HuntTimeline";

const hunt = (id: number) => ({
  id,
  instance_id: 1,
  instance_name: "Radarr",
  command: "MoviesSearch",
  trigger: "auto",
  state: "completed",
  search_units: 1,
  item_count: 1,
  items: [],
  created_at: 1_700_000_000 - id,
  finished_at: null,
  outcome: null,
});

const timeline = (n: number) => {
  const api = mockApi({
    "GET /hunts": (req) => {
      const limit = Number(req.url.searchParams.get("limit"));
      return {
        status: 200,
        body: Array.from({ length: Math.min(n, limit) }, (_, i) => hunt(i + 1)),
      };
    },
  });
  renderPage(<HuntTimeline itemId={1} />);
  return api;
};

describe("hunt timeline", () => {
  it("says when it shows only the latest hunts of many", async () => {
    timeline(25);
    const list = await screen.findByRole("list", { name: "Hunt timeline" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(20);
    expect(screen.getByText("The latest 20 hunts; older ones are not shown.")).toBeTruthy();
  });

  it("adds no note when every hunt is shown", async () => {
    timeline(20);
    const list = await screen.findByRole("list", { name: "Hunt timeline" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(20);
    expect(screen.queryByText(/older ones are not shown/)).toBeNull();
  });
});
