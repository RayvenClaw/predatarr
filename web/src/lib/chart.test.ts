import { describe, expect, it } from "vitest";
import { compact, dayLabel, labelIndexes, niceStep, ticks } from "./chart";

describe("axis maths", () => {
  it("steps the axis in whole, tidy numbers", () => {
    expect([0, 0.4, 1, 1.2, 2, 3, 6, 11, 23, 51, 480].map(niceStep)).toEqual([
      1, 1, 1, 2, 2, 5, 10, 20, 50, 100, 500,
    ]);
    expect(ticks(7)).toEqual([0, 2, 4, 6, 8]);
    expect(ticks(30)).toEqual([0, 10, 20, 30]);
    expect(ticks(25)).toEqual([0, 10, 20, 30]);
    expect(ticks(3)).toEqual([0, 1, 2, 3]);
    expect(ticks(0)).toEqual([0, 1]);
    expect(ticks(1234)).toEqual([0, 500, 1000, 1500]);
    for (const max of [0, 1, 2, 5, 9, 13, 99, 101, 7777]) {
      const axis = ticks(max);
      expect(axis.every(Number.isInteger)).toBe(true);
      expect(axis.at(-1)).toBeGreaterThanOrEqual(max);
      expect(axis.length).toBeLessThanOrEqual(7);
    }
  });

  it("compacts large numbers", () => {
    expect([0, 12, 999, 1000, 1234, 15_800, 2_000_000].map(compact)).toEqual([
      "0",
      "12",
      "999",
      "1K",
      "1.2K",
      "15.8K",
      "2M",
    ]);
  });

  it("labels the latest day and steps back, never more than fit", () => {
    expect(labelIndexes(7, 10)).toEqual([0, 1, 2, 3, 4, 5, 6]);
    expect(labelIndexes(30, 5)).toEqual([0, 6, 12, 18, 24].map((i) => i + 5));
    expect(labelIndexes(30, 5).at(-1)).toBe(29);
    expect(labelIndexes(0, 5)).toEqual([]);
    expect(labelIndexes(1, 0)).toEqual([0]);
  });

  it("formats UTC dates without shifting them", () => {
    expect(dayLabel("2026-10-01")).toMatch(/1/);
    expect(dayLabel("2026-01-01")).toMatch(/1/);
    expect(dayLabel("nonsense")).toBe("nonsense");
    expect(dayLabel("2026-10-20T14")).toBe("14:00");
    expect(dayLabel("2026-10-20T00")).toBe(dayLabel("2026-10-20"));
    expect(dayLabel("2026-10-20T14", true)).toMatch(/14|2:00/);
    expect(dayLabel("2026-10-20T99")).toBe("2026-10-20T99");
  });
});
