import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { apiError, mockApi } from "../../test/mockApi";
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

  it("says how bad each one is and why, in words", async () => {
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
            severity: "warning",
            kind: "backup_failed",
            subject: null,
            detail: "disk_full",
            page: "/settings/data",
          },
          {
            severity: "warning",
            kind: "indexer_failing",
            subject: "Geek",
            detail: "indexer_rate_limited",
            page: "/indexers",
          },
          {
            severity: "warning",
            kind: "instance_sync_failed",
            subject: "Sonarr",
            detail: "something_new",
            page: "/instances",
          },
        ],
      },
    });
    renderPage(<ProblemsCard />);
    const items = await screen.findAllByRole("listitem");
    expect(within(items[0] as HTMLElement).getByText("Error")).toBeTruthy();
    expect(
      within(items[0] as HTMLElement).getByText("The instance rejected the API key."),
    ).toBeTruthy();
    expect(within(items[1] as HTMLElement).getByText("Warning")).toBeTruthy();
    expect(within(items[1] as HTMLElement).getByText("The disk is full.")).toBeTruthy();
    expect(
      within(items[2] as HTMLElement).getByText(
        "The indexer refused the request: too many in a short time, or its limit is reached.",
      ),
    ).toBeTruthy();
    expect(within(items[3] as HTMLElement).getByText("something_new")).toBeTruthy();
  });

  it("has words for a spent indexer, a held download client and an unclean stop", async () => {
    mockApi({
      "GET /system/problems": {
        status: 200,
        body: [
          {
            severity: "warning",
            kind: "indexer_limited",
            subject: "Geek",
            detail: "learned_limit_reached",
            page: "/indexers",
          },
          {
            severity: "warning",
            kind: "download_client_held",
            subject: "Sonarr",
            detail: "paused",
            page: "/downloads",
          },
          {
            severity: "warning",
            kind: "unclean_stop",
            subject: null,
            detail: "lost",
            page: "/settings/system",
          },
        ],
      },
    });
    renderPage(<ProblemsCard />);
    const items = await screen.findAllByRole("listitem");
    const [limited, held, stop] = items as [HTMLElement, HTMLElement, HTMLElement];
    expect(
      within(limited).getByRole("link", { name: "Geek has used up its searches for today" }),
    ).toBeTruthy();
    expect(within(limited).getByText(/learned from the indexer's answers/)).toBeTruthy();
    expect(
      within(held).getByRole("link", { name: "Sonarr waits for its download client" }),
    ).toBeTruthy();
    expect(within(held).getByText(/The client is paused/)).toBeTruthy();
    const link = within(stop).getByRole("link", {
      name: "predatarr restarted after it ended unexpectedly",
    });
    expect(link.getAttribute("href")).toBe("/settings/system");
    expect(within(stop).getByText("It was killed, ran out of memory or lost power.")).toBeTruthy();
  });

  it("says so when it cannot check, instead of vanishing", async () => {
    mockApi({ "GET /system/problems": { status: 500, body: apiError("internal") } });
    renderPage(<ProblemsCard />);
    expect(await screen.findByText("Could not check for problems")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
  });
});
