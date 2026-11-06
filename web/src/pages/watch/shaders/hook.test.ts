import { describe, expect, it } from "vitest";
import { parseHooks, rpn, ShaderError } from "./hook";

const PASS = `// licence text before the first pass is dropped
//!DESC One
//!HOOK MAIN
//!BIND HOOKED
//!SAVE ONE
//!WIDTH MAIN.w 2 *
//!HEIGHT MAIN.h 2 *
//!WHEN OUTPUT.w MAIN.w / 1.2 >
//!COMPONENTS 1
vec4 hook() { return HOOKED_tex(HOOKED_pos); }

//!DESC Two
//!HOOK PREKERNEL
//!BIND HOOKED
//!BIND ONE
vec4 hook() { return ONE_tex(ONE_pos); }
`;

describe("parseHooks", () => {
  it("reads every directive of every pass", () => {
    const [one, two] = parseHooks(PASS);
    expect(one).toMatchObject({
      desc: "One",
      hook: "MAIN",
      binds: ["HOOKED"],
      save: "ONE",
      width: "MAIN.w 2 *",
      height: "MAIN.h 2 *",
      when: "OUTPUT.w MAIN.w / 1.2 >",
    });
    expect(one?.body).not.toContain("licence");
    expect(two).toMatchObject({ hook: "PREKERNEL", binds: ["HOOKED", "ONE"], save: null });
  });

  it("puts the preset's defines at the top of every pass", () => {
    const passes = parseHooks(PASS, { SHARPNESS: "0.8" });
    for (const p of passes) expect(p.body.startsWith("#define SHARPNESS 0.8\n")).toBe(true);
  });

  it("refuses defines that are not a name and a number", () => {
    expect(() => parseHooks(PASS, { "A B": "1" })).toThrow(ShaderError);
    expect(() => parseHooks(PASS, { A: "1;}" })).toThrow(ShaderError);
  });

  it.each([
    ["//!HOOK LUMA\nvec4 hook() { return vec4(0.0); }", "hook point LUMA"],
    ["//!HOOK MAIN\n//!COMPUTE 16 16\nvec4 hook() { return vec4(0.0); }", "//!COMPUTE"],
    ["//!TEXTURE lut\n//!SIZE 2 2\n00ff", "//!TEXTURE"],
    ["//!HOOK MAIN\nvoid main() {}", "without hook()"],
    ["//!DESC no hook\nvec4 hook() { return vec4(0.0); }", "without //!HOOK"],
    ["//!HOOK MAIN\n//!WIDTH MAIN.w sqrt\nvec4 hook() { return vec4(0.0); }", "bad expression"],
    ["//!HOOK MAIN\n//!BIND ../x\nvec4 hook() { return vec4(0.0); }", "bad texture name"],
    ["// just a comment", "no passes"],
  ])("refuses what it does not understand: %s", (source, message) => {
    expect(() => parseHooks(source)).toThrow(message);
  });

  it("refuses an oversized source", () => {
    expect(() => parseHooks("x".repeat(300 * 1024))).toThrow("too long");
  });

  it("reads Windows line ends", () => {
    expect(parseHooks(PASS.replace(/\n/g, "\r\n"))).toHaveLength(2);
  });
});

describe("rpn", () => {
  const sizes: Record<string, { w: number; h: number }> = {
    MAIN: { w: 1920, h: 1080 },
    OUTPUT: { w: 3840, h: 2160 },
  };
  const size = (n: string) => sizes[n];

  it("evaluates mpv's reverse-Polish expressions", () => {
    expect(rpn("MAIN.w 2 *", size)).toBe(3840);
    expect(rpn("OUTPUT.h MAIN.h /", size)).toBe(2);
    expect(rpn("OUTPUT.w MAIN.w / 1.2 > OUTPUT.h MAIN.h / 1.2 > *", size)).toBe(1);
    expect(rpn("OUTPUT.w MAIN.w / 2.0 <", size)).toBe(0);
    expect(rpn("MAIN.w 1920 = !", size)).toBe(0);
    expect(rpn("7 4 % 1 - 2 +", size)).toBe(4);
  });

  it("fails on a texture that does not exist yet, an empty stack and leftovers", () => {
    expect(() => rpn("conv2d_tf.w", size)).toThrow("no texture conv2d_tf");
    expect(() => rpn("*", size)).toThrow(ShaderError);
    expect(() => rpn("1 2", size)).toThrow(ShaderError);
    expect(() => rpn("1 0 /", size)).toThrow(ShaderError);
  });
});
