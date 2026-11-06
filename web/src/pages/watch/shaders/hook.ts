/**
 * Reads mpv user shaders ("hooks", the format Anime4K and most mpv shaders ship in) into passes the
 * WebGL2 runner can plan and compile (docs/specs/streaming.md §41). Only what a fragment pass on
 * the picture needs is understood; anything else is refused with the directive's name, so a shader
 * never runs half-understood.
 */

/** The hook points a pass may attach to, in the order mpv runs them. */
export const STAGES = ["MAIN", "PREKERNEL"] as const;
export type Stage = (typeof STAGES)[number];

export type Pass = {
  desc: string;
  hook: Stage;
  /** Texture names read, as written (`HOOKED` included). */
  binds: string[];
  /** Where the result goes; the hooked texture when not given. */
  save: string | null;
  /** Reverse-Polish size expressions; the hooked texture's size when not given. */
  width: string | null;
  height: string | null;
  when: string | null;
  /** The GLSL of the pass, with `vec4 hook()`. */
  body: string;
};

export class ShaderError extends Error {
  override name = "ShaderError";
}

/** Longest shader source accepted: Anime4K's largest file is about 40 kB. */
export const MAX_SOURCE = 256 * 1024;
const NAME = /^[A-Za-z_][A-Za-z0-9_]{0,63}$/;

/** Splits shader text into passes. `defines` are put at the top of each pass's GLSL. */
export function parseHooks(source: string, defines: Record<string, string> = {}): Pass[] {
  if (source.length > MAX_SOURCE) throw new ShaderError("shader source is too long");
  const prelude = Object.entries(defines)
    .map(([k, v]) => {
      if (!NAME.test(k) || !/^-?[0-9.e+-]{1,24}$/.test(v)) throw new ShaderError(`bad define ${k}`);
      return `#define ${k} ${v}\n`;
    })
    .join("");
  const passes: Pass[] = [];
  let cur: Pass | null = null;
  let inHeader = false;
  const lines = source.replace(/\r\n?/g, "\n").split("\n");
  for (const line of lines) {
    const m = /^\/\/!([A-Z]+)\s*(.*)$/.exec(line.trim());
    if (!m) {
      if (cur) {
        inHeader = false;
        cur.body += line + "\n";
      }
      continue;
    }
    const [, key = "", rest = ""] = m;
    const arg = rest.trim();
    if (!cur || !inHeader) {
      cur = {
        desc: "",
        hook: "" as Stage,
        binds: [],
        save: null,
        width: null,
        height: null,
        when: null,
        body: prelude,
      };
      passes.push(cur);
      inHeader = true;
    }
    switch (key) {
      case "DESC":
        cur.desc = arg.slice(0, 200);
        break;
      case "HOOK":
        if (cur.hook) throw new ShaderError("a pass with two hooks");
        if (!(STAGES as readonly string[]).includes(arg))
          throw new ShaderError(`hook point ${arg.slice(0, 32)} is not supported`);
        cur.hook = arg as Stage;
        break;
      case "BIND":
        if (!NAME.test(arg)) throw new ShaderError("bad texture name");
        if (!cur.binds.includes(arg)) cur.binds.push(arg);
        break;
      case "SAVE":
        if (!NAME.test(arg)) throw new ShaderError("bad texture name");
        cur.save = arg;
        break;
      case "WIDTH":
        cur.width = arg;
        break;
      case "HEIGHT":
        cur.height = arg;
        break;
      case "WHEN":
        cur.when = arg;
        break;
      // Only says how many channels are stored; every texture here keeps four.
      case "COMPONENTS":
        break;
      default:
        throw new ShaderError(`//!${key} is not supported`);
    }
  }
  for (const p of passes) {
    if (!p.hook) throw new ShaderError("a pass without //!HOOK");
    if (!/\bvec4\s+hook\s*\(\s*\)/.test(p.body)) throw new ShaderError("a pass without hook()");
    // Checked now, so a typo fails at load and not on the first frame.
    for (const e of [p.width, p.height, p.when]) if (e !== null) tokens(e);
  }
  if (passes.length === 0) throw new ShaderError("no passes");
  return passes;
}

type Token = number | string;

function tokens(expr: string): Token[] {
  const out: Token[] = [];
  for (const t of expr.trim().split(/\s+/)) {
    if (t === "") continue;
    if (/^[-+]?(\d+\.?\d*|\.\d+)(e[-+]?\d+)?$/i.test(t)) out.push(Number(t));
    else if (/^[A-Za-z_][A-Za-z0-9_]*\.[wh]$/.test(t) || /^[-+*/%<>=!]$/.test(t)) out.push(t);
    else throw new ShaderError(`bad expression term ${t.slice(0, 32)}`);
    if (out.length > 64) throw new ShaderError("expression is too long");
  }
  if (out.length === 0) throw new ShaderError("empty expression");
  return out;
}

export type Size = { w: number; h: number };

/**
 * Evaluates mpv's reverse-Polish size and condition expressions: numbers, `NAME.w`/`NAME.h`, and
 * `+ - * / % > < = !`. A name with no texture yet is an error the caller treats as "skip".
 */
export function rpn(expr: string, size: (name: string) => Size | undefined): number {
  const stack: number[] = [];
  for (const t of tokens(expr)) {
    if (typeof t === "number") {
      stack.push(t);
      continue;
    }
    if (t.includes(".")) {
      const [name = "", dim] = t.split(".");
      const s = size(name);
      if (!s) throw new ShaderError(`no texture ${name}`);
      stack.push(dim === "w" ? s.w : s.h);
      continue;
    }
    if (t === "!") {
      const a = stack.pop();
      if (a === undefined) throw new ShaderError("expression stack is empty");
      stack.push(a ? 0 : 1);
      continue;
    }
    const b = stack.pop();
    const a = stack.pop();
    if (a === undefined || b === undefined) throw new ShaderError("expression stack is empty");
    const r =
      t === "+"
        ? a + b
        : t === "-"
          ? a - b
          : t === "*"
            ? a * b
            : t === "/"
              ? a / b
              : t === "%"
                ? a % b
                : t === ">"
                  ? Number(a > b)
                  : t === "<"
                    ? Number(a < b)
                    : Number(a === b);
    stack.push(r);
  }
  if (stack.length !== 1 || !Number.isFinite(stack[0]))
    throw new ShaderError("expression has no single value");
  return stack[0] ?? 0;
}
