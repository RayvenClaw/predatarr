/**
 * The GLSL ES 3.00 programs around an mpv pass (§41.2): the names mpv gives every bound texture
 * (`NAME_tex`, `NAME_pos`, `NAME_size`, `NAME_pt`, `NAME_texOff`, …), `HOOKED_*` for the hooked one,
 * and mpv's few globals. Positions are 0..1 across the picture with the top row at 0, as in mpv.
 */

export const VERTEX = `#version 300 es
out vec2 v_pos;
void main() {
  // One triangle over the whole target; v_pos runs 0..1 across it.
  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  v_pos = p;
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}
`;

const SUFFIXES = ["raw", "pos", "size", "pt", "mul", "rot", "off", "tex", "texOff"];

/** The fragment program of a pass reading `names` (the hooked stage among them) as `hooked`. */
export function fragment(body: string, names: readonly string[], hooked: string): string {
  const head = [
    "#version 300 es",
    "precision highp float;",
    "precision highp int;",
    "in vec2 v_pos;",
    "out vec4 o_color;",
    "uniform int frame;",
    "uniform float random;",
    "uniform vec2 input_size;",
    "uniform vec2 target_size;",
    "#define tex_offset vec2(0.0)",
  ];
  for (const n of names) {
    head.push(
      `uniform highp sampler2D ${n}_raw;`,
      `uniform vec2 ${n}_size;`,
      `uniform vec2 ${n}_pt;`,
      `#define ${n}_pos v_pos`,
      `#define ${n}_mul 1.0`,
      `#define ${n}_rot mat2(1.0, 0.0, 0.0, 1.0)`,
      `#define ${n}_off vec2(0.0)`,
      `#define ${n}_tex(pos) texture(${n}_raw, (pos))`,
      `#define ${n}_texOff(off) ${n}_tex(v_pos + ${n}_pt * vec2(off))`,
    );
  }
  for (const s of SUFFIXES) head.push(`#define HOOKED_${s} ${hooked}_${s}`);
  return `${head.join("\n")}\n#line 1\n${body}\nvoid main() { o_color = hook(); }\n`;
}

/** Draws the finished picture onto the page: clamped, the top row at the top. */
export const PRESENT = `#version 300 es
precision highp float;
in vec2 v_pos;
out vec4 o_color;
uniform highp sampler2D image;
// A quarter of a screen pixel when the picture is larger than its box, else 0: four taps then
// stand in for a downscaling filter, and a picture already at screen size stays as sharp.
uniform vec2 spread;
void main() {
  vec2 p = vec2(v_pos.x, 1.0 - v_pos.y);
  vec3 c = texture(image, p + vec2(-spread.x, -spread.y)).rgb + texture(image, p + vec2(spread.x, -spread.y)).rgb
    + texture(image, p + vec2(-spread.x, spread.y)).rgb + texture(image, p + spread).rgb;
  o_color = vec4(clamp(c * 0.25, 0.0, 1.0), 1.0);
}
`;
