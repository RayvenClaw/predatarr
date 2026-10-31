import { describe, expect, it } from "vitest";
import { outcomeText } from "./HuntChips";

describe("outcomeText", () => {
  it("says what a search grabbed, not the server's keys", () => {
    const o = { items: 3, still_violating: 1, grabbed: 2, imported: 1 };
    expect(outcomeText(o, "MoviesSearch")).toBe(
      "3 items checked · 1 still needs fixing · 2 releases grabbed · 1 imported",
    );
    expect(outcomeText({ ...o, grabbed: 1, imported: 0 }, "MoviesSearch")).toBe(
      "3 items checked · 1 still needs fixing · 1 release grabbed · none imported",
    );
    expect(outcomeText({ ...o, still_violating: 0, grabbed: 0 }, "EpisodeSearch")).toBe(
      "3 items checked · all fixed · nothing grabbed",
    );
  });

  it("claims no fix or grab for a rescan, which searches nothing", () => {
    const o = { items: 1, still_violating: 0, grabbed: 0, imported: 0 };
    expect(outcomeText(o, "RescanMovie")).toBe("1 item checked");
    expect(outcomeText({ ...o, still_violating: 1 }, "RescanSeries")).toBe(
      "1 item checked · 1 still needs fixing",
    );
  });

  it("ignores what it has no words for", () => {
    expect(outcomeText({ bazarr: { asked: {} }, other: 1 }, "BazarrSearch")).toBe("");
    expect(outcomeText(null)).toBe("");
  });
});
