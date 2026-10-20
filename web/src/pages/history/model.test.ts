import { describe, expect, it } from "vitest";
import type { HistoryDay } from "../../api/queries";
import {
  compact,
  dayLabel,
  labelIndexes,
  niceStep,
  parseHistory,
  summarize,
  ticks,
  writeHistory,
} from "./model";

function day(over: Partial<HistoryDay> = {}): HistoryDay {
  return {
    date: "2026-10-01",
    findings: null,
    hunts: 0,
    failed_hunts: 0,
    searches: 0,
    upgrades: 0,
    checked: 0,
    fixed: 0,
    imports: 0,
    removals: 0,
    ...over,
  };
}

const counts = (violation: number, missing: number) => ({
  total: 100,
  violation,
  missing,
  unknown: 0,
  ok: 100 - violation - missing,
  ignored: 0,
  excluded: 0,
  audio: 0,
  subtitle: 0,
  quality: 0,
  blocked: 0,
});

describe("filters", () => {
  it("accepts only the known ranges and positive instance ids", () => {
    expect(parseHistory(new URLSearchParams("days=90&instance=3"))).toEqual({
      days: 90,
      instance: 3,
    });
    expect(parseHistory(new URLSearchParams("days=45&instance=-1"))).toEqual({
      days: 30,
      instance: null,
    });
    expect(parseHistory(new URLSearchParams("days=abc&instance=1.5"))).toEqual({
      days: 30,
      instance: null,
    });
  });

  it("leaves defaults out of the URL and keeps other params", () => {
    const base = new URLSearchParams("x=1&days=7");
    expect(writeHistory({ days: 30, instance: null }, base).toString()).toBe("x=1");
    expect(writeHistory({ days: 7, instance: 2 }, base).toString()).toBe("x=1&days=7&instance=2");
  });
});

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
  });
});

describe("summary", () => {
  it("totals activity and compares attention across the range", () => {
    const s = summarize([
      day({ searches: 5, checked: 5, fixed: 2, failed_hunts: 1 }),
      day({ findings: counts(10, 2), searches: 3, checked: 3, fixed: 1, imports: 1 }),
      day({ findings: counts(6, 1), removals: 2 }),
      day(),
    ]);
    expect(s).toMatchObject({
      attentionThen: 12,
      attentionNow: 7,
      searches: 8,
      checked: 8,
      fixed: 3,
      imports: 1,
      removals: 2,
      failedHunts: 1,
    });
    expect(s.fixRate).toBeCloseTo(3 / 8);
    expect(s.attentionSince).toBe("2026-10-01");
  });

  it("has nothing to compare when only one day has counts", () => {
    const s = summarize([day(), day({ findings: counts(4, 1) })]);
    expect(s.attentionNow).toBe(5);
    expect(s.attentionSince).toBeNull();
  });

  it("has no rate and no attention numbers without data", () => {
    const s = summarize([day(), day()]);
    expect(s.fixRate).toBeNull();
    expect(s.attentionNow).toBeNull();
    expect(s.attentionThen).toBeNull();
  });
});
