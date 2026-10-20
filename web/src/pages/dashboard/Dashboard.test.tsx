import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { instance } from "../../test/fixtures";
import { apiError, mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { parseFilters } from "../findings/filters";
import { DashboardPage } from "./DashboardPage";

describe("dashboard", () => {
  it("links each tile to a list holding exactly what the tile counts", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
      "GET /stats": {
        status: 200,
        body: [
          {
            instance_id: 1,
            statuses: { violation: 2, missing: 1, ignored: 1 },
            kinds: { audio: 1, missing: 1 },
            blocked: 1,
          },
        ],
      },
    });
    renderPage(<DashboardPage />);
    const card = await screen.findByRole("region", { name: "Movies" });
    const filtersOf = (name: RegExp) => {
      const href = within(card).getByRole("link", { name }).getAttribute("href") ?? "";
      return parseFilters(new URLSearchParams(href.split("?")[1]));
    };
    // Kinds count only actionable items: an ignored item with the kind must not be listed.
    expect(filtersOf(/^1 Audio$/)).toMatchObject({
      instance: 1,
      kind: ["audio"],
      status: ["violation", "missing"],
    });
    // Blocked counts violations only.
    expect(filtersOf(/^1 Blocked$/)).toMatchObject({
      instance: 1,
      blocked: true,
      status: ["violation"],
    });
    expect(filtersOf(/^1 Ignored$/)).toMatchObject({ status: ["ignored"] });
  });

  it("starts a hunt on an instance and reports a refusal", async () => {
    const api = mockApi({
      "GET /instances": {
        status: 200,
        body: [instance({ id: 1, name: "Movies" }), instance({ id: 2, name: "Shows" })],
      },
      "GET /stats": { status: 200, body: [] },
      "POST /instances/1/hunt": { status: 202 },
      "POST /instances/2/hunt": {
        status: 409,
        body: apiError("instance_paused", "Resume or enable the instance first."),
      },
    });
    renderPage(<DashboardPage />);
    const movies = await screen.findByRole("region", { name: "Movies" });
    fireEvent.click(within(movies).getByRole("button", { name: /Hunt now/ }));
    await within(movies).findByText("Hunt on Movies started.");
    expect(api.find("POST", "/instances/1/hunt")).toHaveLength(1);

    const shows = screen.getByRole("region", { name: "Shows" });
    fireEvent.click(within(shows).getByRole("button", { name: /Hunt now/ }));
    await within(shows).findByText(/Resume or enable the instance first/);
    await waitFor(() => expect(api.find("POST", "/instances/2/hunt")).toHaveLength(1));
  });

  it("offers no hunt on a paused instance", async () => {
    mockApi({
      "GET /instances": {
        status: 200,
        body: [instance({ id: 1, name: "Movies", paused_reason: "user" })],
      },
      "GET /stats": { status: 200, body: [] },
    });
    renderPage(<DashboardPage />);
    const card = await screen.findByRole("region", { name: "Movies" });
    expect(within(card).getByRole("button", { name: /Hunt now/ })).toHaveProperty("disabled", true);
  });
});
