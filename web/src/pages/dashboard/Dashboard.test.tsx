import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { instance } from "../../test/fixtures";
import { mockApi } from "../../test/mockApi";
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
});
