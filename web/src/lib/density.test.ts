import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import page from "../../index.html?raw";
import early from "../../public/theme.js?raw";
import { applyDensity, loadDensity, saveDensity, useDensityPref } from "./density";

afterEach(() => {
  localStorage.clear();
  delete document.documentElement.dataset.density;
  saveDensity("comfortable");
  localStorage.clear();
});

describe("density", () => {
  it("is comfortable unless compact was saved", () => {
    expect(loadDensity()).toBe("comfortable");
    localStorage.setItem("predatarr.density", "compact");
    expect(loadDensity()).toBe("compact");
    localStorage.setItem("predatarr.density", "<b>");
    expect(loadDensity()).toBe("comfortable");
  });

  it("sets and clears data-density on the page", () => {
    applyDensity("compact");
    expect(document.documentElement.dataset.density).toBe("compact");
    applyDensity("comfortable");
    expect(document.documentElement.dataset.density).toBeUndefined();
  });

  it("saves the choice, applies it and tells every reader", () => {
    const { result } = renderHook(() => useDensityPref());
    expect(result.current).toBe("comfortable");
    act(() => saveDensity("compact"));
    expect(result.current).toBe("compact");
    expect(localStorage.getItem("predatarr.density")).toBe("compact");
    expect(document.documentElement.dataset.density).toBe("compact");
  });

  it("is applied before the first paint by the same file as the theme", () => {
    localStorage.setItem("predatarr.density", "compact");
    new Function(early)();
    expect(document.documentElement.dataset.density).toBe("compact");
    expect(page).toContain('src="/theme.js"');
  });
});
