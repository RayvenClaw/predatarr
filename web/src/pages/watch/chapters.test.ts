import { describe, expect, it } from "vitest";
import { chapterAt, clock, shares, skippable, skipTarget, type Chapter } from "./chapters";

const list: Chapter[] = [
  { start_ms: 0, end_ms: 60_000, title: "Recap", skip: "recap" },
  { start_ms: 60_000, end_ms: 150_000, title: "Opening", skip: "intro" },
  { start_ms: 150_000, end_ms: 3_000_000, title: "Episode", skip: null },
  { start_ms: 3_000_000, end_ms: 3_300_000, title: "Credits", skip: "credits" },
];

describe("chapters", () => {
  it("finds the chapter that plays", () => {
    expect(chapterAt(list, 0)).toBe(0);
    expect(chapterAt(list, 59.9)).toBe(0);
    expect(chapterAt(list, 60)).toBe(1);
    expect(chapterAt(list, 99999)).toBe(3);
    expect(chapterAt([], 5)).toBe(-1);
  });

  it("offers a skip only inside a named chapter and not on its last second", () => {
    expect(skippable(list, 10)?.skip).toBe("recap");
    expect(skippable(list, 70)?.skip).toBe("intro");
    expect(skippable(list, 149.5)).toBeUndefined();
    expect(skippable(list, 500)).toBeUndefined();
    expect(skippable(list, 3010)?.skip).toBe("credits");
  });

  it("ignores a kind it has no words for", () => {
    const odd: Chapter[] = [{ start_ms: 0, end_ms: 9000, title: "x", skip: "unknown" }];
    expect(skippable(odd, 1)).toBeUndefined();
  });

  it("skips to the end of the chapter", () => {
    expect(skipTarget({ start_ms: 60_000, end_ms: 150_000, title: "Opening", skip: "intro" })).toBe(
      150,
    );
  });

  it("formats clocks and shares", () => {
    expect(clock(65)).toBe("1:05");
    expect(clock(3725)).toBe("1:02:05");
    expect(clock(-3)).toBe("0:00");
    const s = shares(list, 3_300_000);
    expect(s.reduce((a, b) => a + b, 0)).toBeCloseTo(100);
    expect(shares(list, 0).length).toBe(4);
    expect(shares([], 0)).toEqual([]);
  });
});
