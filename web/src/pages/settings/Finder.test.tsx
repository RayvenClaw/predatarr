import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { findSettings, SETTINGS_ELSEWHERE, SETTINGS_SECTIONS } from "./index";
import { mockApi } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { SettingsPage } from "./SettingsPage";

const open = (path: string) => renderPage(<SettingsPage />, { path, route: "/settings/:group?" });

describe("findSettings", () => {
  it("finds a card by its name, its words or a name it goes by", () => {
    expect(findSettings("snap")[0]?.title).toBe("Scheduled snapshots");
    expect(findSettings("2fa")[0]?.title).toBe("Two-factor sign-in");
    expect(findSettings("wireguard")[0]?.title).toBe("Proxies");
    expect(findSettings("sabnzbd")[0]?.to).toBe("/settings/connections#settings-download-clients");
  });

  it("needs every word, and puts a title that starts with the query first", () => {
    expect(findSettings("backup")[0]?.title).toBe("Backup");
    expect(findSettings("backup zzz")).toEqual([]);
    expect(findSettings("   ")).toEqual([]);
    const titles = findSettings("keys").map((h) => h.title);
    expect(titles.slice(0, 2)).toEqual(["API keys", "AI keys"]);
  });

  it("reaches the settings of other pages, and hides what a proxy sign-in cannot use", () => {
    expect(findSettings("radarr")[0]?.to).toBe("/instances");
    expect(findSettings("authenticator").map((h) => h.title)).toContain("Two-factor sign-in");
    expect(findSettings("authenticator", { local: false })).toEqual([]);
  });

  it("names every card of a group once, with a way to find it", () => {
    const ids = SETTINGS_SECTIONS.map((x) => `${x.group}/${x.id}`);
    expect(new Set(ids).size).toBe(ids.length);
    for (const x of SETTINGS_SECTIONS) {
      expect(findSettings(x.title).map((h) => h.to)).toContain(
        `/settings/${x.group}#settings-${x.id}`,
      );
    }
    for (const e of SETTINGS_ELSEWHERE)
      expect(findSettings(e.title).map((h) => h.to)).toContain(e.to);
  });
});

describe("the finder", () => {
  it("lists what matches on a Settings page and goes to it", async () => {
    mockApi({ "GET /auth/me": { status: 200, body: { kind: "user", name: "admin" } } });
    open("/settings/system");
    const box = await screen.findByRole("searchbox", { name: "Find a setting" });
    fireEvent.change(box, { target: { value: "retention" } });
    const hits = await screen.findByRole("list", { name: "Matching settings" });
    const link = within(hits).getByRole("link", { name: "Data retention" });
    expect(link.getAttribute("href")).toBe("/settings/data#settings-retention");
    fireEvent.click(link);
    await waitFor(() => expect(currentLocation()).toBe("/settings/data"));
    expect(
      (screen.getByRole("searchbox", { name: "Find a setting" }) as HTMLInputElement).value,
    ).toBe("");
  });

  it("says so when nothing is called that", async () => {
    mockApi({ "GET /auth/me": { status: 200, body: { kind: "user", name: "admin" } } });
    open("/settings/system");
    fireEvent.change(await screen.findByRole("searchbox", { name: "Find a setting" }), {
      target: { value: "qqqq" },
    });
    expect(await screen.findByText(/Nothing is called that/)).toBeTruthy();
  });
});
