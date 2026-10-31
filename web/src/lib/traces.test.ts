import { expect, it } from "vitest";
import { forgetSessionTraces, MANUAL_SEARCH_KEY, NZB_FILTER_KEY } from "./traces";

it("leaves no search or release name behind, and nothing else is touched", () => {
  sessionStorage.setItem(MANUAL_SEARCH_KEY, '{"q":"a search"}');
  sessionStorage.setItem(NZB_FILTER_KEY, "a name");
  localStorage.setItem("predatarr.watch.resume", '{"A.Release.Name":{"t":100,"at":1}}');
  localStorage.setItem("predatarr.theme", "dark");
  forgetSessionTraces();
  expect(sessionStorage.getItem(MANUAL_SEARCH_KEY)).toBeNull();
  expect(sessionStorage.getItem(NZB_FILTER_KEY)).toBeNull();
  expect(localStorage.getItem("predatarr.watch.resume")).toBeNull();
  expect(localStorage.getItem("predatarr.theme")).toBe("dark");
});
