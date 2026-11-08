import { describe, expect, it } from "vitest";
import { endOfDay, skippedText, tomorrow } from "./actions";

describe("skipped items", () => {
  it("say nothing when the server applied the action to every item", () => {
    expect(skippedText("hunt", 0)).toBe("");
  });

  it("name every reason the server has for each action", () => {
    expect(skippedText("hunt", 1)).toBe(
      "1 item skipped: ignored, or a search for it is still running.",
    );
    expect(skippedText("reset", 1)).toBe(
      "1 item had nothing to reset or is being searched right now.",
    );
    expect(skippedText("reset", 1200)).toBe(
      `${(1200).toLocaleString()} items had nothing to reset or are being searched right now.`,
    );
    expect(skippedText("ignore", 2)).toBe("2 items already had this state.");
  });
});

describe("an ignore until a date", () => {
  it("lasts through the whole day picked", () => {
    expect(endOfDay("2026-11-10")).toBe(new Date(2026, 10, 11).getTime() / 1000);
    // Across a month and a year.
    expect(endOfDay("2026-12-31")).toBe(new Date(2027, 0, 1).getTime() / 1000);
  });

  it("never ends within the minutes left of today when tomorrow is picked", () => {
    const left = (endOfDay(tomorrow()) ?? 0) - Date.now() / 1000;
    expect(left).toBeGreaterThan(24 * 3600 - 2 * 3600);
  });

  it("takes no date that does not exist", () => {
    for (const bad of ["2026-02-30", "2026-13-01", "2026-1-01", "", "tomorrow"]) {
      expect(endOfDay(bad)).toBeNull();
    }
  });
});
