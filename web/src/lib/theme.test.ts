import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import page from "../../index.html?raw";
import early from "../../public/theme.js?raw";
import { followThemeChanges, saveTheme, useThemePref } from "./theme";

describe("theme before the app loads", () => {
  afterEach(() => {
    localStorage.clear();
    delete document.documentElement.dataset.theme;
    vi.restoreAllMocks();
  });

  // What the browser does with public/theme.js, run in this window.
  const run = () => {
    new Function(early)();
  };

  it.each([
    ["dark", "dark"],
    ["light", "light"],
    ["system", undefined],
    ["<b>", undefined],
  ])("applies a stored %s choice", (stored, theme) => {
    localStorage.setItem("predatarr.theme", stored);
    run();
    expect(document.documentElement.dataset.theme).toBe(theme);
  });

  it("follows the system when storage is blocked", () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new DOMException("denied", "SecurityError");
    });
    expect(run).not.toThrow();
    expect(document.documentElement.dataset.theme).toBeUndefined();
  });

  it("runs as a blocking script in <head>, below <base>", () => {
    // Vite appends the bundle's stylesheets and module script to the end of <head>, after it.
    const head = page.slice(0, page.indexOf("</head>"));
    expect(head.indexOf('<script src="/theme.js"></script>')).toBeGreaterThan(
      head.indexOf("<base "),
    );
  });
});

describe("theme preference", () => {
  afterEach(() => {
    localStorage.clear();
    delete document.documentElement.dataset.theme;
  });

  it("is the same in every menu, and follows a choice made in another tab", () => {
    const stop = followThemeChanges();
    const sidebar = renderHook(() => useThemePref());
    const drawer = renderHook(() => useThemePref());
    act(() => saveTheme("dark"));
    expect(sidebar.result.current).toBe("dark");
    expect(drawer.result.current).toBe("dark");

    // Another tab picks Light: only this tab's storage event says so.
    localStorage.setItem("predatarr.theme", "light");
    act(() => {
      window.dispatchEvent(new StorageEvent("storage", { key: "predatarr.theme" }));
    });
    expect(sidebar.result.current).toBe("light");
    expect(document.documentElement.dataset.theme).toBe("light");
    // Another key leaves it alone; clearing the storage returns to the system theme.
    localStorage.setItem("predatarr.theme", "dark");
    act(() => {
      window.dispatchEvent(new StorageEvent("storage", { key: "other" }));
    });
    expect(drawer.result.current).toBe("light");
    localStorage.clear();
    act(() => {
      window.dispatchEvent(new StorageEvent("storage", { key: null }));
    });
    expect(drawer.result.current).toBe("system");
    expect(document.documentElement.dataset.theme).toBeUndefined();
    stop();
  });
});
