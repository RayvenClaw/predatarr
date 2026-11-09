import { beforeEach, describe, expect, it } from "vitest";
import { STREAM_ORIGIN_KEY } from "../../lib/traces";
import { loadOrigin, MAX_TRIED, movedOn, saveOrigin } from "./origin";

const search = "0123456789abcdef0123456789abcdef";

beforeEach(() => sessionStorage.clear());

describe("stream origins", () => {
  it("keeps where each stream came from, for the tab", () => {
    saveOrigin("s1", { search, row: 3, tried: [] });
    saveOrigin("s2", { search, row: 5, tried: [3] });
    expect(loadOrigin("s1")).toEqual({ search, row: 3, tried: [] });
    expect(loadOrigin("s2")).toEqual({ search, row: 5, tried: [3] });
    expect(loadOrigin("s3")).toBeNull();
  });

  it("keeps only the last twenty streams", () => {
    for (let i = 0; i < 25; i++) saveOrigin(`s${i}`, { search, row: i, tried: [] });
    expect(loadOrigin("s0")).toBeNull();
    expect(loadOrigin("s24")?.row).toBe(24);
  });

  it("drops what is not an origin", () => {
    saveOrigin("s1", { search: "not hex", row: 1, tried: [] });
    saveOrigin("bad id!", { search, row: 1, tried: [] });
    saveOrigin("s2", { search, row: -1, tried: [] });
    expect(sessionStorage.getItem(STREAM_ORIGIN_KEY)).toBeNull();
    sessionStorage.setItem(STREAM_ORIGIN_KEY, JSON.stringify([["s1", { search, row: 1.5 }], "x"]));
    expect(loadOrigin("s1")).toBeNull();
    sessionStorage.setItem(STREAM_ORIGIN_KEY, "{");
    expect(loadOrigin("s1")).toBeNull();
  });

  it("adds the row it moved on from to the tried ones", () => {
    expect(movedOn({ search, row: 4, tried: [1] }, 9)).toEqual({ search, row: 9, tried: [1, 4] });
    const many = Array.from({ length: MAX_TRIED }, (_, i) => i + 100);
    expect(movedOn({ search, row: 4, tried: many }, 9).tried).toHaveLength(MAX_TRIED);
  });
});
