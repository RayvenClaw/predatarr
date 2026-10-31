import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// The state lives in the module and a listener stays on the window for good, so every test gets a
// fresh module and removes what it added.
async function load() {
  vi.resetModules();
  return import("./install");
}

function stubWorker(register: (url: URL) => Promise<unknown>) {
  Object.defineProperty(navigator, "serviceWorker", { configurable: true, value: { register } });
}

describe("install support", () => {
  const added: [string, EventListener][] = [];

  beforeEach(() => {
    const add = window.addEventListener.bind(window);
    vi.spyOn(window, "addEventListener").mockImplementation(
      (type: string, fn: EventListenerOrEventListenerObject, options?: unknown) => {
        added.push([type, fn as EventListener]);
        add(type, fn, options as AddEventListenerOptions);
      },
    );
  });

  afterEach(() => {
    for (const [type, fn] of added.splice(0)) window.removeEventListener(type, fn);
    vi.restoreAllMocks();
    Reflect.deleteProperty(navigator, "serviceWorker");
    Reflect.deleteProperty(navigator, "maxTouchPoints");
  });

  it("registers the worker beside <base href>, whatever the address", async () => {
    const register = vi.fn(() => Promise.resolve());
    stubWorker(register);
    const { startInstallSupport } = await load();
    startInstallSupport();
    await vi.waitFor(() => expect(register).toHaveBeenCalledOnce());
    expect(String(register.mock.calls[0]?.at(0))).toBe(new URL("sw.js", document.baseURI).href);
  });

  it("keeps the browser's offer until it is used", async () => {
    stubWorker(() => Promise.resolve());
    const { install, startInstallSupport, useInstall } = await load();
    startInstallSupport();
    const { result } = renderHook(useInstall);
    expect(result.current.offered).toBe(false);

    const prompt = vi.fn(() => Promise.resolve());
    act(() => {
      window.dispatchEvent(Object.assign(new Event("beforeinstallprompt"), { prompt }));
    });
    expect(result.current.offered).toBe(true);

    await act(() => install());
    expect(prompt).toHaveBeenCalledOnce();
    expect(result.current.offered).toBe(false);
  });

  it("does not hold the browser's own install banner back", async () => {
    stubWorker(() => Promise.resolve());
    const { startInstallSupport } = await load();
    startInstallSupport();
    const event = new Event("beforeinstallprompt", { cancelable: true });
    window.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(false);
  });

  it("knows when it was just installed", async () => {
    stubWorker(() => Promise.resolve());
    const { startInstallSupport, useInstall } = await load();
    startInstallSupport();
    const { result } = renderHook(useInstall);
    act(() => {
      window.dispatchEvent(new Event("appinstalled"));
    });
    expect(result.current).toMatchObject({ installed: true, offered: false });
  });

  it("reads a refused worker as a certificate the device does not trust", async () => {
    stubWorker(() => Promise.reject(new DOMException("SSL certificate error", "SecurityError")));
    const { startInstallSupport, useInstall } = await load();
    startInstallSupport();
    const { result } = renderHook(useInstall);
    await vi.waitFor(() => expect(result.current.untrusted).toBe(true));
  });

  it("says nothing about the certificate when the server was only out of reach", async () => {
    const register = vi.fn(() => Promise.reject(new TypeError("Failed to fetch")));
    stubWorker(register);
    const { startInstallSupport, useInstall } = await load();
    startInstallSupport();
    const { result } = renderHook(useInstall);
    await vi.waitFor(() => expect(register).toHaveBeenCalled());
    await act(async () => {});
    expect(result.current.untrusted).toBe(false);
  });

  it("works in a browser with no service workers", async () => {
    const { startInstallSupport, useInstall } = await load();
    expect(() => startInstallSupport()).not.toThrow();
    expect(renderHook(useInstall).result.current.untrusted).toBe(false);
  });

  it.each([
    ["Mozilla/5.0 (Linux; Android 15; Pixel 9) Chrome/140", 5, "android"],
    ["Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)", 5, "ios"],
    ["Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Safari/605", 5, "ios"],
    ["Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Safari/605", 0, "other"],
    ["Mozilla/5.0 (X11; Linux x86_64) Chrome/140", 0, "other"],
  ])("tells %s (%i touch points) apart", async (agent, touch, expected) => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue(agent);
    Object.defineProperty(navigator, "maxTouchPoints", { configurable: true, value: touch });
    const { platform } = await load();
    expect(platform()).toBe(expected);
  });
});
