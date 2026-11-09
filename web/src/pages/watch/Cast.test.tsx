import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { CastMenu, castAbilities, intentFor } from "./Cast";

const LINK = {
  url: "https://predatarr.lan:9797/cast/s1/1793000000/ab/master.m3u8?audio=1",
  http_url: null as string | null,
  expires_at: 1793000000,
};

function menu(over: { audio?: number | null } = {}) {
  return renderPage(
    <CastMenu
      id="s1"
      audio={over.audio === undefined ? 1 : over.audio}
      at={95}
      onRemote={() => {}}
      onOpenChange={() => {}}
    />,
  );
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("cast links", () => {
  it("hands a link to a player app on Android with its scheme and type", () => {
    expect(intentFor("http://192.168.1.5:9797/cast/s1/99/ab/master.m3u8?audio=1")).toBe(
      "intent://192.168.1.5:9797/cast/s1/99/ab/master.m3u8?audio=1#Intent;scheme=http;type=application/vnd.apple.mpegurl;end",
    );
    expect(intentFor("not a url")).toBeNull();
  });

  it("knows what the browser can do", () => {
    vi.stubGlobal("navigator", { userAgent: "Mozilla/5.0 (Linux; Android 14) Chrome/130" });
    expect(castAbilities().android).toBe(true);
    vi.stubGlobal("navigator", { userAgent: "Mozilla/5.0 (Macintosh) Safari/605" });
    expect(castAbilities().android).toBe(false);
  });
});

describe("the Cast menu", () => {
  it("asks for a link only when opened, for the audio track in use", async () => {
    const api = mockApi({ "POST /stream/s1/cast": { status: 200, body: LINK } });
    menu();
    expect(api.find("POST", "/stream/s1/cast")).toHaveLength(0);
    fireEvent.click(screen.getByRole("button", { name: "Play on another screen" }));
    expect(
      await screen.findByRole("menuitem", { name: "Copy link for a player app" }),
    ).toBeTruthy();
    expect(api.find("POST", "/stream/s1/cast")[0]?.body).toEqual({ audio: 1 });
    expect(screen.getByText(/works for 12 hours or until this stream stops/)).toBeTruthy();
    expect(screen.getByText(/allow casting over http in Settings/)).toBeTruthy();
  });

  it("copies the http link when Settings allow it, as a TV cannot trust our certificate", async () => {
    const write = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { userAgent: "x", clipboard: { writeText: write } });
    mockApi({
      "POST /stream/s1/cast": {
        status: 200,
        body: { ...LINK, http_url: "http://predatarr.lan:9797/cast/s1/1793000000/ab/master.m3u8" },
      },
    });
    menu({ audio: null });
    fireEvent.click(screen.getByRole("button", { name: "Play on another screen" }));
    fireEvent.click(await screen.findByRole("menuitem", { name: "Copy link for a player app" }));
    await waitFor(() => expect(write).toHaveBeenCalledWith(expect.stringMatching(/^http:\/\//)));
    expect(await screen.findByRole("menuitem", { name: "Link copied" })).toBeTruthy();
    expect(screen.queryByText(/allow casting over http/)).toBeNull();
  });

  it("offers a player app only on Android, and a TV only where the browser has a picker", async () => {
    vi.stubGlobal("navigator", { userAgent: "Mozilla/5.0 (Linux; Android 14) Chrome/130" });
    mockApi({ "POST /stream/s1/cast": { status: 200, body: LINK } });
    menu();
    fireEvent.click(screen.getByRole("button", { name: "Play on another screen" }));
    const app = await screen.findByRole("menuitem", { name: "Open in a player app" });
    expect(app.getAttribute("href")).toMatch(/^intent:\/\/predatarr\.lan:9797\/cast\/s1\//);
    expect(screen.queryByRole("menuitem", { name: /TV/ })).toBeNull();
  });

  it("says when no link could be made", async () => {
    mockApi({
      "POST /stream/s1/cast": {
        status: 409,
        body: { error: { code: "not_ready", message: "The stream is not ready yet." } },
      },
    });
    menu();
    fireEvent.click(screen.getByRole("button", { name: "Play on another screen" }));
    expect(await screen.findByText("No link could be made. Try again.")).toBeTruthy();
  });
});

describe("external desktop players", () => {
  it("offers a playlist, a vlc link and commands on the same link, off Android", async () => {
    const write = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", {
      userAgent: "Mozilla/5.0 (X11; Linux) Firefox/130",
      clipboard: { writeText: write },
    });
    mockApi({ "POST /stream/s1/cast": { status: 200, body: LINK } });
    menu();
    fireEvent.click(screen.getByRole("button", { name: "Play on another screen" }));
    expect(await screen.findByRole("menuitem", { name: /Download a playlist/ })).toBeTruthy();
    expect(screen.getByRole("menuitem", { name: "Open in VLC" }).getAttribute("href")).toBe(
      `vlc://${LINK.url}`,
    );
    fireEvent.click(screen.getByRole("menuitem", { name: "Copy the mpv command" }));
    await waitFor(() => expect(write).toHaveBeenCalledWith(`mpv '${LINK.url}'`));
    expect(await screen.findByText("The mpv command copied.")).toBeTruthy();
  });

  it("leaves them out on Android, which has the intent", async () => {
    vi.stubGlobal("navigator", { userAgent: "Mozilla/5.0 (Linux; Android 14) Chrome/130" });
    mockApi({ "POST /stream/s1/cast": { status: 200, body: LINK } });
    menu();
    fireEvent.click(screen.getByRole("button", { name: "Play on another screen" }));
    await screen.findByRole("menuitem", { name: "Open in a player app" });
    expect(screen.queryByRole("menuitem", { name: /Download a playlist/ })).toBeNull();
  });
});

describe("while on a TV", () => {
  it("keeps the TV's link when the menu opens again, so the TV does not start over", async () => {
    let n = 0;
    const api = mockApi({
      "POST /stream/s1/cast": () => {
        n += 1;
        return { status: 200, body: { ...LINK, url: LINK.url.replace("/ab/", `/ab${n}/`) } };
      },
    });
    const view = menu();
    const caster = view.container.querySelector("video") as HTMLVideoElement;
    caster.play = vi.fn().mockResolvedValue(undefined);
    const trigger = screen.getByRole("button", { name: "Play on another screen" });
    fireEvent.click(trigger);
    await screen.findByRole("menuitem", { name: "Copy link for a player app" });
    const first = caster.getAttribute("src");
    expect(first).toContain("/ab1/");
    // Safari's AirPlay says the element now plays on a TV.
    Object.defineProperty(caster, "webkitCurrentPlaybackTargetIsWireless", {
      configurable: true,
      value: true,
    });
    fireEvent(caster, new Event("webkitcurrentplaybacktargetiswirelesschanged"));
    await waitFor(() => expect(trigger.getAttribute("aria-description")).toBe("Playing on a TV"));
    fireEvent.click(trigger);
    fireEvent.click(trigger);
    await waitFor(() => expect(api.find("POST", "/stream/s1/cast")).toHaveLength(2));
    await screen.findByRole("menuitem", { name: "Copy link for a player app" });
    expect(caster.getAttribute("src")).toBe(first);
    // Back on this screen, the next cast takes the newest link.
    Object.defineProperty(caster, "webkitCurrentPlaybackTargetIsWireless", {
      configurable: true,
      value: false,
    });
    fireEvent(caster, new Event("webkitcurrentplaybacktargetiswirelesschanged"));
    await waitFor(() => expect(caster.getAttribute("src")).toContain("/ab2/"));
  });
});
