import { describe, expect, it } from "vitest";
import { arrange, MAX_HEIGHT, MIN_HEIGHT, moveTo, parseLayout, resize } from "./layout";

const stored = (cards: unknown) => JSON.stringify({ cards });

describe("dashboard layout", () => {
  it("keeps only known cards with sizes in range from storage", () => {
    expect(
      parseLayout(
        stored([
          { id: "instance:2", cols: 2, height: 400 },
          { id: "discovery", cols: 1 },
          // A repeat, an unknown card, sizes out of range or of the wrong type.
          { id: "instance:2", cols: 1 },
          { id: "instance:x", cols: 1 },
          { id: "<img>", cols: 1 },
          { id: "instance:3", cols: 0 },
          { id: "instance:4", cols: 9 },
          { id: "instance:5", cols: 1.5 },
          { id: "instance:6", cols: 1, height: MIN_HEIGHT - 1 },
          { id: "instance:7", cols: 1, height: MAX_HEIGHT + 1 },
          { id: "instance:8", cols: 1, height: "400" },
          null,
          "instance:9",
        ]),
      ),
    ).toEqual([
      { id: "instance:2", cols: 2, height: 400 },
      { id: "discovery", cols: 1 },
    ]);
  });

  it("falls back to the default layout on anything but a stored layout", () => {
    for (const raw of [null, "", "{", "null", "[]", '{"cards":{}}', "x".repeat(100_001)]) {
      expect(parseLayout(raw)).toEqual([]);
    }
  });

  it("puts a card the layout does not know after the card it follows by default", () => {
    const layout = [
      { id: "discovery", cols: 1 },
      { id: "instance:2", cols: 2 },
      { id: "instance:1", cols: 1 },
      // Removed since: dropped.
      { id: "instance:9", cols: 1 },
    ];
    expect(arrange(layout, ["instance:1", "instance:2", "instance:3", "discovery"])).toEqual([
      { id: "discovery", cols: 1 },
      { id: "instance:2", cols: 2 },
      { id: "instance:3", cols: 1 },
      { id: "instance:1", cols: 1 },
    ]);
    expect(arrange([], ["instance:1", "discovery"]).map((c) => c.id)).toEqual([
      "instance:1",
      "discovery",
    ]);
    expect(arrange([{ id: "discovery", cols: 1 }], ["instance:1", "discovery"])[0]?.id).toBe(
      "instance:1",
    );
  });

  it("moves a card within the bounds of the list", () => {
    const cards = ["a", "b", "c"].map((id) => ({ id, cols: 1 }));
    const ids = (l: typeof cards) => l.map((c) => c.id).join("");
    expect(ids(moveTo(cards, "a", 2))).toBe("bca");
    expect(ids(moveTo(cards, "c", 0))).toBe("cab");
    expect(ids(moveTo(cards, "c", 5))).toBe("abc");
    expect(moveTo(cards, "a", -1)).toBe(cards);
  });

  it("sizes a card within range, snapped, and lets it take its row's height again", () => {
    const cards = [{ id: "a", cols: 1 }];
    expect(resize(cards, "a", { cols: 9, height: 403 })).toEqual([
      { id: "a", cols: 4, height: 400 },
    ]);
    expect(resize(cards, "a", { cols: 0, height: 10 })).toEqual([
      { id: "a", cols: 1, height: MIN_HEIGHT },
    ]);
    expect(resize([{ id: "a", cols: 2, height: 400 }], "a", { height: undefined })).toEqual([
      { id: "a", cols: 2 },
    ]);
  });
});
