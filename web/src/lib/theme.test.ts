import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import page from "../../index.html?raw";
import early from "../../public/theme.js?raw";
import { applyTheme, BAR_COLORS, followThemeChanges, saveTheme, useThemePref } from "./theme";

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

describe("the phone's status bar", () => {
  const fs = async () =>
    (await import(/* @vite-ignore */ `node:${"fs"}`)) as {
      readFileSync: (path: string, encoding: "utf8") => string;
    };

  afterEach(() => {
    document.head.querySelectorAll('meta[name="theme-color"]').forEach((m) => m.remove());
    delete document.documentElement.dataset.theme;
  });

  function addTags() {
    const parsed = new DOMParser().parseFromString(page, "text/html");
    parsed.querySelectorAll('meta[name="theme-color"]').forEach((m) => {
      document.head.append(document.importNode(m, true));
    });
    return [...document.head.querySelectorAll<HTMLMetaElement>('meta[name="theme-color"]')];
  }

  it("takes each theme's page background", async () => {
    const css = (await fs()).readFileSync("src/styles.css", "utf8");
    expect(css).toContain(`--bg: ${BAR_COLORS.light};`);
    expect(css).toContain(`--bg: ${BAR_COLORS.dark};`);
  });

  it("follows a manual choice, and the system again without one", () => {
    const tags = addTags();
    expect(tags).toHaveLength(2);
    const colors = () => tags.map((t) => t.getAttribute("content"));
    const system = colors();
    expect(system).toEqual([BAR_COLORS.light, BAR_COLORS.dark]);
    applyTheme("dark");
    expect(colors()).toEqual([BAR_COLORS.dark, BAR_COLORS.dark]);
    applyTheme("light");
    expect(colors()).toEqual([BAR_COLORS.light, BAR_COLORS.light]);
    applyTheme("system");
    expect(colors()).toEqual(system);
  });
});
