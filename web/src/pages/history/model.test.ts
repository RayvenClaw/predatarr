import { describe, expect, it } from "vitest";
import type { HistoryDay } from "../../api/queries";
import {
  daysOf,
  formatDays,
  formatLever,
  formatSetting,
  heldNotes,
  parseHistory,
  sameEstimate,
  summarize,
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
    expect(parseHistory(new URLSearchParams("days=90&instance=3&view=table"))).toEqual({
      hours: null,
      days: 90,
      instance: 3,
      view: "table",
    });
    expect(parseHistory(new URLSearchParams("days=45&instance=-1&view=pie"))).toEqual({
      hours: null,
      days: 30,
      instance: null,
      view: "chart",
    });
    expect(parseHistory(new URLSearchParams("days=abc&instance=1.5"))).toEqual({
      hours: null,
      days: 30,
      instance: null,
      view: "chart",
    });
  });

  it("leaves defaults out of the URL and keeps other params", () => {
    const base = new URLSearchParams("x=1&days=7&view=table");
    expect(
      writeHistory({ hours: null, days: 30, instance: null, view: "chart" }, base).toString(),
    ).toBe("x=1");
    expect(
      writeHistory({ hours: null, days: 7, instance: 2, view: "table" }, base).toString(),
    ).toBe("x=1&days=7&instance=2&view=table");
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

describe("hourly range", () => {
  it("round-trips through the URL, ignores unknown hours and counts whole days", () => {
    const f = parseHistory(new URLSearchParams("hours=72&days=90"));
    expect(f.hours).toBe(72);
    expect(writeHistory(f, new URLSearchParams()).toString()).toBe("hours=72");
    expect(parseHistory(new URLSearchParams("hours=5")).hours).toBeNull();
  });

  it("counts the UTC days the hours reach into, the current hour included", () => {
    const at = (iso: string) => Date.parse(iso);
    const h24 = parseHistory(new URLSearchParams("hours=24"));
    const h72 = parseHistory(new URLSearchParams("hours=72"));
    // 02:30: the last 24 hours start at 03:00 yesterday.
    expect(daysOf(h24, at("2026-11-06T02:30:00Z"))).toBe(2);
    expect(daysOf(h72, at("2026-11-06T02:30:00Z"))).toBe(4);
    // 23:30: the current hour is the 24th of today.
    expect(daysOf(h24, at("2026-11-06T23:30:00Z"))).toBe(1);
    expect(daysOf(h72, at("2026-11-06T23:30:00Z"))).toBe(3);
    expect(daysOf(parseHistory(new URLSearchParams("days=90")), at("2026-11-06T02:30:00Z"))).toBe(
      90,
    );
  });
});

describe("forecast wording", () => {
  it("gives a length no finer than it is known", () => {
    expect(formatDays(0.4)).toBe("Under a day");
    expect(formatDays(1.2)).toBe("1 day");
    expect(formatDays(40.4)).toBe("40 days");
    expect(formatDays(59.4)).toBe("59 days");
    expect(formatDays(120)).toBe("4 months");
    expect(formatDays(800)).toBe("2 years");
  });

  it("calls days that read alike no change", () => {
    expect(
      sameEstimate({ round_days: 40.1, clear_days: 300 }, { round_days: 39.8, clear_days: 301 }),
    ).toBe(true);
    expect(
      sameEstimate({ round_days: 40, clear_days: null }, { round_days: 40, clear_days: 90 }),
    ).toBe(false);
    expect(
      sameEstimate({ round_days: 20, clear_days: 90 }, { round_days: 40, clear_days: 90 }),
    ).toBe(false);
  });

  it("shows time settings as times and the rest as counts", () => {
    expect(formatSetting("item_cooldown", 302_400)).toBe("3 days 12 h");
    expect(formatSetting("cycle_interval", 900)).toBe("15 min");
    expect(formatSetting("daily_search_cap", 1000)).toBe("1,000");
    expect(formatLever("batch")).toBe("Batch sizes together");
  });

  it("names only the reasons that apply", () => {
    const none = {
      blocked: 0,
      ignored: 0,
      given_up: 0,
      looping: 0,
      no_release: 0,
      in_progress: 0,
      not_hunted: 0,
      batch_off: 0,
    };
    expect(heldNotes(none)).toEqual([]);
    expect(heldNotes({ ...none, blocked: 1200, batch_off: 3 })).toEqual([
      "1,200 blocked",
      "3 with a batch size of 0",
    ]);
    expect(heldNotes({ ...none, in_progress: 50 })).toEqual(["50 being searched or downloaded"]);
  });
});
