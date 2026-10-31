import { fireEvent, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useInstall, install, platform, type InstallState, type Platform } from "../../lib/install";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { InstallCard } from "./InstallCard";

vi.mock("../../lib/install", () => ({
  install: vi.fn(() => Promise.resolve()),
  platform: vi.fn(),
  useInstall: vi.fn(),
}));

const FINGERPRINT = "AB:CD:EF";

function show(state: Partial<InstallState>, on: Platform = "android") {
  vi.mocked(useInstall).mockReturnValue({
    installed: false,
    offered: false,
    untrusted: false,
    ...state,
  });
  vi.mocked(platform).mockReturnValue(on);
  return renderPage(<InstallCard />);
}

describe("install card", () => {
  beforeEach(() => {
    vi.mocked(install).mockClear();
  });

  it("opens the browser's dialog when the browser offers an install", async () => {
    mockApi({});
    show({ offered: true });
    fireEvent.click(screen.getByRole("button", { name: "Install predatarr" }));
    expect(install).toHaveBeenCalledOnce();
  });

  it("tells a phone with no offer how to install from the browser", () => {
    mockApi({});
    show({}, "ios");
    expect(screen.getByText(/tap Share, then Add to Home Screen/)).toBeTruthy();
  });

  it("leaves an installed app with nothing to do", () => {
    mockApi({});
    show({ installed: true, offered: true, untrusted: true });
    expect(screen.getByText("predatarr is installed on this device.")).toBeTruthy();
    expect(screen.queryByRole("button")).toBeNull();
    expect(screen.queryByRole("link")).toBeNull();
  });

  it("asks nothing of the server while the device trusts it", () => {
    const api = mockApi({});
    show({});
    expect(api.find("GET", "/system/certificate")).toEqual([]);
  });

  it("walks an untrusting phone through installing the certificate", async () => {
    mockApi({ "GET /system/certificate": { status: 200, body: { sha256: FINGERPRINT } } });
    show({ untrusted: true }, "ios");
    expect(screen.getByText(/does not trust the server's certificate/)).toBeTruthy();
    const link = await screen.findByRole("link", { name: "Download certificate" });
    expect(link.getAttribute("href")).toMatch(/\/api\/v1\/system\/certificate\/download$/);
    expect(screen.getByText(/Certificate Trust Settings/)).toBeTruthy();
    expect(screen.getByText(FINGERPRINT)).toBeTruthy();
  });

  it("offers no certificate when the server has none of its own to give", async () => {
    const api = mockApi({ "GET /system/certificate": { status: 200, body: { sha256: null } } });
    show({ untrusted: true });
    await vi.waitFor(() => expect(api.find("GET", "/system/certificate")).toHaveLength(1));
    expect(screen.getByText(/does not trust the server's certificate/)).toBeTruthy();
    expect(screen.queryByRole("link")).toBeNull();
  });
});
