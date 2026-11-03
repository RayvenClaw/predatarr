import { beforeEach, describe, expect, it } from "vitest";
import { clock, loadPosition, savePosition, type SharedPosition } from "./resume";

beforeEach(() => localStorage.clear());

describe("resume position", () => {
  it("remembers where a release was left", () => {
    savePosition("Film", 2472.9, 7200, 1000);
    expect(loadPosition("Film")).toBe(2472);
    expect(loadPosition("Other")).toBeNull();
  });

  it("goes on from another device when that one is later", () => {
    const at = (seconds: number, updated_at: number): SharedPosition => ({ seconds, updated_at });
    savePosition("Film", 2000, 7200, 5_000_000);
    expect(loadPosition("Film", at(3000, 6000))).toBe(3000);
    expect(loadPosition("Film", at(3000, 4000))).toBe(2000);
    expect(loadPosition("Other", at(3000, 4000))).toBe(3000);
  });

  it("forgets what another device finished or started over", () => {
    savePosition("Film", 2000, 7200, 5_000_000);
    expect(loadPosition("Film", { seconds: 0, updated_at: 6000 })).toBeNull();
  });

  it("has only its own position when the server has none or does not answer", () => {
    savePosition("Film", 2000, 7200, 5_000_000);
    expect(loadPosition("Film", { seconds: 0, updated_at: 0 })).toBe(2000);
    expect(loadPosition("Film", null)).toBe(2000);
  });

  it("says what it kept, 0 when it cleared", () => {
    expect(savePosition("Film", 2000.7, 7200, 1)).toBe(2000);
    expect(savePosition("Film", 7190, 7200, 2)).toBe(0);
    expect(savePosition("Film", 3, 7200, 3)).toBe(0);
  });

  it("forgets the start and the end of a film", () => {
    savePosition("Film", 2000, 7200, 1);
    savePosition("Film", 5, 7200, 2);
    expect(loadPosition("Film")).toBeNull();
    savePosition("Film", 2000, 7200, 3);
    savePosition("Film", 7190, 7200, 4);
    expect(loadPosition("Film")).toBeNull();
  });

  it("keeps only the latest releases", () => {
    for (let i = 0; i < 60; i++) savePosition(`Film ${i}`, 100, 7200, i);
    expect(loadPosition("Film 59")).toBe(100);
    expect(loadPosition("Film 0")).toBeNull();
    expect(
      Object.keys(JSON.parse(localStorage.getItem("predatarr.watch.resume.v2") ?? "{}")),
    ).toHaveLength(50);
  });

  it("ignores damaged storage", () => {
    localStorage.setItem("predatarr.watch.resume", "{nope");
    expect(loadPosition("Film")).toBeNull();
    localStorage.setItem("predatarr.watch.resume", "[1,2]");
    expect(loadPosition("Film")).toBeNull();
    savePosition("Film", 100, 7200, 1);
    expect(loadPosition("Film")).toBe(100);
  });

  it("formats times", () => {
    expect(clock(0)).toBe("0:00");
    expect(clock(2472)).toBe("41:12");
    expect(clock(3723)).toBe("1:02:03");
    expect(clock(Number.NaN)).toBe("0:00");
    expect(clock(-5)).toBe("0:00");
  });
});

describe("resume position with damaged entries", () => {
  it("saves beside an entry that is not an object", () => {
    localStorage.setItem("predatarr.watch.resume.v2", '{"x":null,"y":5,"z":{"t":"a"}}');
    expect(() => savePosition("Film", 100, 7200, 1)).not.toThrow();
    expect(loadPosition("Film")).toBe(100);
    expect(loadPosition("x")).toBeNull();
    expect(loadPosition("y")).toBeNull();
  });
});
