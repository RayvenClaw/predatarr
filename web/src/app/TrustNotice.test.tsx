import { fireEvent, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { platform, useInstall, type InstallState, type Platform } from "../lib/install";
import { renderPage } from "../test/render";
import { TrustNotice } from "./TrustNotice";

vi.mock("../lib/install", () => ({ platform: vi.fn(), useInstall: vi.fn() }));

function show(state: Partial<InstallState>, on: Platform = "android", path = "/") {
  vi.mocked(useInstall).mockReturnValue({
    installed: false,
    offered: false,
    untrusted: false,
    ...state,
  });
  vi.mocked(platform).mockReturnValue(on);
  return renderPage(<TrustNotice />, { path });
}

const notice = () => screen.queryByText(/does not trust predatarr's certificate/);

describe("trust notice", () => {
  afterEach(() => localStorage.clear());

  it("sends an untrusting phone to the certificate steps from any page", () => {
    show({ untrusted: true }, "android", "/findings");
    expect(notice()).toBeTruthy();
    const link = screen.getByRole("link", { name: "Set up this device" });
    expect(link.getAttribute("href")).toBe("/settings/system#settings-install");
  });

  it("stays away from a trusting device, an installed app and a desktop", () => {
    show({});
    expect(notice()).toBeNull();
    show({ untrusted: true, installed: true });
    expect(notice()).toBeNull();
    show({ untrusted: true }, "other");
    expect(notice()).toBeNull();
  });

  it("leaves the steps to the page that shows them", () => {
    show({ untrusted: true }, "ios", "/settings/system");
    expect(notice()).toBeNull();
  });

  it("stays closed once closed", () => {
    const { unmount } = show({ untrusted: true });
    fireEvent.click(screen.getByRole("button", { name: "Not now" }));
    expect(notice()).toBeNull();
    unmount();
    show({ untrusted: true });
    expect(notice()).toBeNull();
  });
});
