import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { ProblemsCard } from "./ProblemsCard";

describe("Problems card", () => {
  it("lists what is wrong with a link to the page that fixes it", async () => {
    mockApi({
      "GET /system/problems": {
        status: 200,
        body: [
          {
            severity: "error",
            kind: "instance_paused",
            subject: "Radarr",
            detail: "auth_failed",
            page: "/instances",
          },
          {
            severity: "error",
            kind: "disk_low",
            subject: null,
            detail: null,
            page: "/settings/system",
          },
        ],
      },
    });
    renderPage(<ProblemsCard />);
    const link = await screen.findByRole("link", { name: "Radarr is paused" });
    expect(link.getAttribute("href")).toBe("/instances");
    expect(
      screen.getByRole("link", { name: /Free disk space on the data volume is low/ }),
    ).toBeTruthy();
  });

  it("shows nothing when nothing is wrong", async () => {
    const api = mockApi({ "GET /system/problems": { status: 200, body: [] } });
    const { container } = renderPage(<ProblemsCard />);
    await new Promise((r) => setTimeout(r, 50));
    expect(api.find("GET", "/system/problems")).toHaveLength(1);
    expect(container.textContent).toBe("");
  });
});
