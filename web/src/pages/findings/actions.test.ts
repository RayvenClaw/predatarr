import { describe, expect, it } from "vitest";
import { skippedText } from "./actions";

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
