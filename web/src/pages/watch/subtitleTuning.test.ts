import { beforeEach, describe, expect, it } from "vitest";
import {
  applyLook,
  clampDelay,
  DEFAULT_LOOK,
  loadDelay,
  loadLook,
  saveDelay,
  saveLook,
  shiftCues,
} from "./subtitleTuning";

beforeEach(() => localStorage.clear());

const cue = (startTime: number, endTime: number) => ({
  startTime,
  endTime,
  line: "auto" as number | "auto",
});

describe("the delay", () => {
  it("is kept per release and forgotten at zero", () => {
    saveDelay("a", 1.25);
    saveDelay("b", -2);
    expect(loadDelay("a")).toBe(1.3);
    expect(loadDelay("b")).toBe(-2);
    expect(loadDelay("c")).toBe(0);
    saveDelay("a", 0);
    expect(loadDelay("a")).toBe(0);
    expect(JSON.parse(localStorage.getItem("predatarr.watch.subdelay.v1") ?? "{}")).toEqual({
      b: -2,
    });
  });

  it("stays within a minute either way and survives damaged storage", () => {
    expect(clampDelay(500)).toBe(60);
    expect(clampDelay(-500)).toBe(-60);
    expect(clampDelay(Number.NaN)).toBe(0);
    localStorage.setItem("predatarr.watch.subdelay.v1", '{"a":"x","b":3}');
    expect(loadDelay("a")).toBe(0);
    expect(loadDelay("b")).toBe(3);
  });
});

describe("moving cues", () => {
  it("shifts from the original times, so a second shift does not add up", () => {
    const c = cue(10, 12);
    const tracks = [{ cues: [c] }];
    shiftCues(tracks, 2, 0);
    expect([c.startTime, c.endTime]).toEqual([12, 14]);
    shiftCues(tracks, -1, 0);
    expect([c.startTime, c.endTime]).toEqual([9, 11]);
    shiftCues(tracks, 0, 0);
    expect([c.startTime, c.endTime]).toEqual([10, 12]);
  });

  it("never goes before the start, and lifts the line", () => {
    const c = cue(1, 3);
    shiftCues([{ cues: [c] }], -5, 4);
    expect([c.startTime, c.endTime, c.line]).toEqual([0, 0, -5]);
    shiftCues([{ cues: [c] }], 0, 0);
    expect(c.line).toBe("auto");
    shiftCues([{ cues: null }], 1, 0);
  });
});

describe("the look", () => {
  it("round trips and falls back on what it does not know", () => {
    saveLook({ size: 150, color: "yellow", background: "none", lift: 2 });
    expect(loadLook()).toEqual({ size: 150, color: "yellow", background: "none", lift: 2 });
    localStorage.setItem("predatarr.watch.sublook.v1", '{"size":13,"color":"url(x)","lift":9}');
    expect(loadLook()).toEqual(DEFAULT_LOOK);
  });

  it("goes to the video as custom properties, from a fixed list of colours", () => {
    const el = document.createElement("video");
    applyLook(el, { size: 125, color: "cyan", background: "solid", lift: 0 });
    expect(el.style.getPropertyValue("--cue-size")).toBe("125%");
    expect(el.style.getPropertyValue("--cue-color")).toBe("#6fe7ff");
    expect(el.style.getPropertyValue("--cue-bg")).toBe("rgb(0 0 0)");
  });
});
