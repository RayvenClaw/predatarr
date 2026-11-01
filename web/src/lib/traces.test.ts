import { expect, it } from "vitest";
import {
  fingerprint,
  forgetSessionTraces,
  LIBRARY_SCROLL_KEY,
  MANUAL_SEARCH_KEY,
  NZB_FILTER_KEY,
} from "./traces";

it("leaves no search or release name behind, and nothing else is touched", () => {
  sessionStorage.setItem(MANUAL_SEARCH_KEY, '{"q":"a search"}');
  sessionStorage.setItem(NZB_FILTER_KEY, "a name");
  sessionStorage.setItem(LIBRARY_SCROLL_KEY, "abc|100");
  localStorage.setItem("predatarr.watch.resume", '{"A.Release.Name":{"t":100,"at":1}}');
  localStorage.setItem("predatarr.theme", "dark");
  forgetSessionTraces();
  expect(sessionStorage.getItem(MANUAL_SEARCH_KEY)).toBeNull();
  expect(sessionStorage.getItem(NZB_FILTER_KEY)).toBeNull();
  expect(sessionStorage.getItem(LIBRARY_SCROLL_KEY)).toBeNull();
  expect(localStorage.getItem("predatarr.watch.resume")).toBeNull();
  expect(localStorage.getItem("predatarr.theme")).toBe("dark");
});

it("tells texts apart without keeping them", () => {
  expect(fingerprint("q=a film")).toBe(fingerprint("q=a film"));
  expect(fingerprint("q=a film")).not.toBe(fingerprint("q=b film"));
  expect(fingerprint("q=a film")).not.toContain("film");
});
