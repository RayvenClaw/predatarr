import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { instance } from "../../test/fixtures";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { DetachButton } from "./DetachButton";

const report = (applied: boolean) => ({
  instance_id: 7,
  applied,
  nothing: false,
  parts: [
    { part: "indexers", items: ["indexer entry Torrent indexers (predatarr)"], error: null },
    { part: "webhook", items: [], error: null },
    { part: "formats", items: ["2 language formats deleted"], error: null },
    { part: "delay", items: [], error: "instance_unreachable" },
  ],
});

describe("detach", () => {
  it("shows what would be taken back, then takes it back", async () => {
    const api = mockApi({
      "GET /instances/{id}/detach": { status: 200, body: report(false) },
      "POST /instances/{id}/detach": { status: 200, body: report(true) },
    });
    renderPage(<DetachButton inst={instance({ id: 7, name: "Movies" })} />);
    fireEvent.click(screen.getByRole("button", { name: "Detach from Radarr" }));
    const dialog = await screen.findByRole("dialog");
    expect(await within(dialog).findByText(/indexer entry Torrent indexers/)).toBeTruthy();
    expect(within(dialog).getByText(/2 language formats deleted/)).toBeTruthy();
    expect(within(dialog).getByText(/could not be read \(instance_unreachable\)/)).toBeTruthy();
    expect(api.find("POST", "/instances/7/detach")).toHaveLength(0);
    fireEvent.click(within(dialog).getByRole("button", { name: "Detach" }));
    await waitFor(() => expect(api.find("POST", "/instances/7/detach")).toHaveLength(1));
    expect(await within(dialog).findByText(/The instance is paused/)).toBeTruthy();
  });
});
