import { describe, expect, it } from "vitest";
import { parseHooks } from "./hook";
import { plan, SOURCE } from "./plan";

const p = (head: string) => `${head}\nvec4 hook() { return HOOKED_tex(HOOKED_pos); }\n`;
const hd = { w: 1920, h: 1080 };
const uhd = { w: 3840, h: 2160 };

describe("plan", () => {
  it("runs passes in stage order, MAIN before PREKERNEL, whatever the file order", () => {
    const passes = parseHooks(
      [
        p("//!DESC late\n//!HOOK PREKERNEL\n//!BIND HOOKED\n//!BIND STATS"),
        p("//!DESC stats\n//!HOOK MAIN\n//!BIND HOOKED\n//!SAVE STATS"),
        p("//!DESC main\n//!HOOK MAIN\n//!BIND HOOKED"),
      ].join("\n"),
    );
    const out = plan(passes, hd, uhd);
    expect(out.steps.map((s) => passes[s.pass]?.desc)).toEqual(["stats", "main", "late"]);
    // The last pass reads the stats saved by the first and the picture of the second.
    const late = out.steps[2];
    expect(late?.inputs.map((i) => i.name)).toEqual(["PREKERNEL", "STATS"]);
    expect(late?.inputs[0]?.slot).toBe(out.steps[1]?.slot);
    expect(late?.inputs[1]?.slot).toBe(out.steps[0]?.slot);
    expect(out.final.slot).toBe(late?.slot);
  });

  it("skips a pass whose WHEN is false or whose texture is missing, as mpv does", () => {
    const passes = parseHooks(
      [
        p("//!DESC up\n//!HOOK MAIN\n//!BIND HOOKED\n//!SAVE UP\n//!WHEN OUTPUT.w MAIN.w / 1.2 >"),
        p("//!DESC uses up\n//!HOOK MAIN\n//!BIND HOOKED\n//!BIND UP"),
        p("//!DESC always\n//!HOOK MAIN\n//!BIND HOOKED"),
      ].join("\n"),
    );
    expect(plan(passes, hd, uhd).steps).toHaveLength(3);
    const same = plan(passes, hd, hd);
    expect(same.steps.map((s) => passes[s.pass]?.desc)).toEqual(["always"]);
  });

  it("sizes results by WIDTH/HEIGHT and lets later passes read the new size", () => {
    const passes = parseHooks(
      [
        p("//!DESC x2\n//!HOOK MAIN\n//!BIND HOOKED\n//!WIDTH MAIN.w 2 *\n//!HEIGHT MAIN.h 2 *"),
        p(
          "//!DESC half\n//!HOOK MAIN\n//!BIND HOOKED\n//!WIDTH HOOKED.w 2 /\n//!HEIGHT HOOKED.h 2 /",
        ),
        p("//!DESC fit\n//!HOOK MAIN\n//!BIND HOOKED\n//!WIDTH OUTPUT.w\n//!HEIGHT OUTPUT.h"),
      ].join("\n"),
    );
    const out = plan(passes, { w: 1280, h: 720 }, { w: 1000, h: 500 });
    expect(out.steps.map((s) => s.size)).toEqual([
      { w: 2560, h: 1440 },
      { w: 1280, h: 720 },
      { w: 1000, h: 500 },
    ]);
    expect(out.steps[0]?.inputs[0]?.slot).toBe(SOURCE);
    expect(out.final.size).toEqual({ w: 1000, h: 500 });
  });

  it("reuses a texture once nothing reads it, never one a pass reads while writing", () => {
    const chain = Array.from({ length: 12 }, (_, i) =>
      p(`//!DESC c${i}\n//!HOOK MAIN\n//!BIND HOOKED`),
    ).join("\n");
    const out = plan(parseHooks(chain), hd, hd);
    expect(out.steps).toHaveLength(12);
    expect(out.slots).toHaveLength(2);
    for (const s of out.steps) for (const i of s.inputs) expect(i.slot).not.toBe(s.slot);
  });

  it("refuses absurd texture sizes", () => {
    const passes = parseHooks(p("//!HOOK MAIN\n//!BIND HOOKED\n//!WIDTH MAIN.w 100 *"));
    expect(() => plan(passes, hd, uhd)).toThrow("texture");
  });

  it("with no pass to run draws the film itself", () => {
    const passes = parseHooks(p("//!HOOK MAIN\n//!BIND HOOKED\n//!WHEN 0"));
    expect(plan(passes, hd, uhd)).toEqual({
      steps: [],
      slots: [],
      final: { slot: SOURCE, size: hd },
    });
  });
});
