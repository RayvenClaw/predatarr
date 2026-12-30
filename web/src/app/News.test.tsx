import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { Schemas } from "../api/client";
import { expectNoAxeViolations } from "../test/axe";
import { mockApi } from "../test/mockApi";
import { renderApp } from "../test/render";

const UPDATES: Schemas["Updates"] = {
  current: "7.1.0",
  released: true,
  enabled: false,
  available: null,
  last_run_at: null,
  last_ok_at: null,
  last_error: null,
  unseen: false,
};
const release = (version: string, notes: string) => ({
  version,
  date: "2027-01-02",
  url: `https://github.com/RayvenClaw/predatarr/releases/tag/v${version}`,
  notes,
});

function mock(updates: Partial<Schemas["Updates"]>, notes: Partial<Schemas["UpdateNotes"]> = {}) {
  let now = { ...UPDATES, ...updates };
  return mockApi({
    "GET /auth/me": { status: 200, body: { kind: "user", name: "admin" } },
    "GET /instances": { status: 200, body: [] },
    "GET /stats": { status: 200, body: [] },
    "GET /system/updates": () => ({ status: 200, body: now }),
    "PUT /system/updates": (c) => {
      now = { ...now, ...(c.body as { enabled: boolean }) };
      return { status: 200, body: now };
    },
    "POST /system/updates/check": () => {
      now = { ...now, available: "7.2.0", last_run_at: 1, last_ok_at: 1 };
      return { status: 200, body: now };
    },
    "GET /system/updates/notes": {
      status: 200,
      body: { available: [], installed: [release("7.1.0", "- Installed news")], ...notes },
    },
    "POST /system/updates/seen": { status: 204 },
  });
}

describe("What's new", () => {
  it("opens once after an update and is seen when closed", async () => {
    const api = mock({ unseen: true });
    renderApp();
    const dialog = await screen.findByRole("dialog", { name: "predatarr was updated to 7.1.0" });
    expect(within(dialog).getByText("Installed news")).toBeTruthy();
    await expectNoAxeViolations();
    expect(api.find("POST", "/system/updates/seen")).toHaveLength(0);
    const buttons = within(dialog).getAllByRole("button", { name: "Close" });
    fireEvent.click(buttons[buttons.length - 1] as HTMLElement);
    await waitFor(() => expect(api.find("POST", "/system/updates/seen")).toHaveLength(1));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("stays away without an update, and shows no button without a newer version", async () => {
    const api = mock({});
    renderApp();
    await screen.findByRole("heading", { name: "Dashboard" });
    await waitFor(() => expect(api.find("GET", "/system/updates")).not.toHaveLength(0));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByRole("button", { name: /is available/ })).toBeNull();
  });

  it("tells of a newer version beside the brand", async () => {
    mock({ available: "7.2.0" }, { available: [release("7.2.0", "- Coming news")] });
    renderApp();
    const [button] = await screen.findAllByRole("button", {
      name: /^Version 7\.2\.0 is available/,
    });
    fireEvent.click(button as HTMLElement);
    const dialog = await screen.findByRole("dialog", { name: "What's new" });
    expect(await within(dialog).findByText("Coming news")).toBeTruthy();
    expect(within(dialog).getByRole("heading", { name: "Version 7.1.0, installed" })).toBeTruthy();
    expect(within(dialog).getByRole("link", { name: "How to update" }).getAttribute("href")).toBe(
      "https://github.com/RayvenClaw/predatarr/blob/v7.2.0/docs/upgrading.md",
    );
  });

  it("is off until switched on in Settings, and then asks at once", async () => {
    const api = mock({});
    renderApp("/settings/system");
    const toggle = await screen.findByRole<HTMLInputElement>("switch", {
      name: /Check for new versions/,
    });
    expect(toggle.checked).toBe(false);
    expect(api.find("POST", "/system/updates/check")).toHaveLength(0);
    fireEvent.click(toggle);
    expect(await screen.findByText("Version 7.2.0 is available.")).toBeTruthy();
    expect(api.find("PUT", "/system/updates")[0]?.body).toEqual({ enabled: true });
    expect(api.find("POST", "/system/updates/check")).toHaveLength(1);
  });

  it("says why a check failed", async () => {
    mock({ enabled: true, last_run_at: 1, last_error: "rate_limited" });
    renderApp("/settings/system");
    expect(await screen.findByText(/takes no more questions from this address/)).toBeTruthy();
  });
});
