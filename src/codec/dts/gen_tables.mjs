// Generates src/codec/dts/tables.rs from the text of ETSI TS 102 114 V1.6.1 (Annex D), as extracted from
// the public PDF. The text is untrusted data: it is only split into numbers, every table is checked as it
// is read, and the script stops on anything it does not expect. Run in a throwaway container:
//   docker run --rm --network none --read-only --cap-drop ALL --security-opt no-new-privileges \
//     -v /path/to/specs:/s:ro,Z -v $PWD/src/codec/dts/gen_tables.mjs:/g.mjs:ro,Z --entrypoint node \
//     predatarr-web-dev:local /g.mjs /s/dts.txt > src/codec/dts/tables.rs
import { readFileSync } from "node:fs";

const lines = readFileSync(process.argv[2], "latin1").split("\n");
const fail = (msg) => {
  process.stderr.write(`gen_tables: ${msg}\n`);
  process.exit(1);
};
// The line of a heading in Annex D (after the table of contents).
const heading = (text, from = 14000) => {
  const at = lines.findIndex((l, i) => i >= from && l.startsWith(text));
  if (at < 0) fail(`no heading ${text}`);
  return at;
};
const region = (from, to) => lines.slice(heading(from), heading(to));
const isPage = (l) => /ETSI/.test(l);
const num = (t) => {
  const v = Number(t.replace(",", "."));
  if (!Number.isFinite(v)) fail(`not a number: ${t}`);
  return v;
};
const tokens = (l) => l.trim().split(/\s+/).filter(Boolean);
const isInt = (t) => /^-?\d+$/.test(t);

// D.1: index, level, dB repeated across the line; "invalid" rows end the table.
function scaleTable(from, to, size) {
  const out = new Map();
  for (const l of region(from, to)) {
    if (isPage(l)) continue;
    const t = tokens(l);
    if (t.length === 0 || t.length % 3 !== 0 || !isInt(t[0])) continue;
    for (let i = 0; i < t.length; i += 3) {
      if (t[i + 1] === "invalid") continue;
      if (!isInt(t[i]) || !isInt(t[i + 1])) fail(`${from}: ${l}`);
      out.set(Number(t[i]), Number(t[i + 1]));
    }
  }
  const v = [...Array(size).keys()].map((i) => out.get(i) ?? fail(`${from}: no row ${i}`));
  if (out.size !== size) fail(`${from}: ${out.size} rows`);
  for (let i = 1; i < size; i++) if (v[i] < v[i - 1]) fail(`${from}: falls at ${i}`);
  return v;
}

// D.2: ABITS, step x 2^22, nominal.
function stepTable(from, to) {
  const v = [];
  for (const l of region(from, to)) {
    const t = tokens(l);
    if (t.length !== 3 || !isInt(t[0]) || t[1] === "invalid") continue;
    if (Number(t[0]) !== v.length || !isInt(t[1])) fail(`${from}: ${l}`);
    const step = Number(t[1]);
    if (v.length > 0 && Math.abs(step / 2 ** 22 - num(t[2])) > 0.03 * num(t[2]) + 1e-6) fail(`${from}: ${l}`);
    v.push(step);
  }
  if (v.length !== 27) fail(`${from}: ${v.length} rows`);
  return v;
}

// D.3: index, value pairs.
function jointTable() {
  const out = new Map();
  for (const l of region("D.3", "D.4")) {
    if (isPage(l)) continue;
    const t = tokens(l);
    if (t.length === 0 || t.length % 2 !== 0 || !isInt(t[0])) continue;
    for (let i = 0; i < t.length; i += 2) out.set(Number(t[i]), num(t[i + 1]));
  }
  const v = [...Array(129).keys()].map((i) => out.get(i) ?? fail(`D.3: no row ${i}`));
  if (out.size !== 129 || v[64] !== 1) fail("D.3: shape");
  // 0.5 dB steps (the low half is printed in Q-something rounding, so allow 1 %).
  for (let i = 1; i < 129; i++) {
    const r = v[i] / v[i - 1];
    if (Math.abs(r - 10 ** (0.5 / 20)) > 0.01) fail(`D.3: step at ${i}`);
  }
  return v;
}

// D.8: index and four columns.
function firTable() {
  const cols = [[], [], [], []];
  for (const l of region("D.8", "D.9")) {
    const t = tokens(l);
    if (t.length !== 5 || !isInt(t[0])) continue;
    if (Number(t[0]) !== cols[0].length) fail(`D.8: ${l}`);
    for (let c = 0; c < 4; c++) cols[c].push(num(t[c + 1]));
  }
  if (cols[0].length !== 512) fail(`D.8: ${cols[0].length} rows`);
  // The printed symmetry: the two QMF prototypes are odd around the middle, the LFE ones even.
  for (let i = 0; i < 256; i++) {
    if (cols[0][i] !== -cols[0][511 - i] || cols[1][i] !== -cols[1][511 - i]) fail(`D.8: QMF row ${i}`);
    if (cols[2][i] !== cols[2][511 - i] || cols[3][i] !== cols[3][511 - i]) fail(`D.8: LFE row ${i}`);
  }
  return cols;
}

// D.5: tables named "Table A3" and so on, printed side by side. A row's triples (level, length, code)
// belong to the table whose name stands closest above its first column.
function huffmanTables() {
  const tables = new Map();
  let group = [];
  let sawData = false;
  for (const raw of region("D.5     Huffman", "D.6     Block")) {
    if (isPage(raw)) continue;
    const names = [...raw.matchAll(/Table ((?:S[A-E]|[A-G])\d+)\b/g)];
    if (names.length > 0) {
      if (sawData) group = [];
      sawData = false;
      for (const m of names) {
        if (tables.has(m[1])) fail(`D.5: ${m[1]} twice`);
        tables.set(m[1], []);
        group.push({ name: m[1], col: m.index });
      }
      continue;
    }
    // Thousands are printed with a space: "15 062".
    const l = raw.replace(/(\d) (\d{3})(?!\d)/g, "$1$2");
    const t = [...l.matchAll(/-?\d+/g)];
    if (t.length === 0 || t.length % 3 !== 0 || /[A-Za-z]/.test(l) || group.length === 0) continue;
    sawData = true;
    for (let i = 0; i < t.length; i += 3) {
      const col = t[i].index;
      let best = group[0];
      for (const g of group) if (Math.abs(g.col - col) < Math.abs(best.col - col)) best = g;
      tables.get(best.name).push(t.slice(i, i + 3).map((m) => Number(m[0])));
    }
  }
  // The printed D65 stops at -30: levels 31, -31, 32 and -32 are missing, and so is exactly the code
  // space of four 15-bit codes (the prefix 1110000101100). They are filled in the order every other 65-level
  // table ends with (v odd, -v even, descending); generated frames compared with ffmpeg's decoder confirm it
  // (docs/specs/streaming.md §26).
  const d65 = tables.get("D65");
  if (d65 && d65.length === 61 && !d65.some((r) => Math.abs(r[0]) > 30)) {
    d65.push([31, 15, 28851], [-31, 15, 28850], [32, 15, 28849], [-32, 15, 28848]);
  }
  // The printed D129 has level 37 twice and -37 never: the rows read "37 11 1582" and "37 11 1581", where
  // every other pair of the table is v followed by -v. The second is -37.
  const d129 = tables.get("D129");
  const sevens = d129 ? d129.filter((r) => r[0] === 37) : [];
  if (sevens.length === 2 && !d129.some((r) => r[0] === -37) && sevens[1][2] === 1581) sevens[1][0] = -37;
  for (const [name, rows] of tables) {
    const n = Number(name.replace(/^S?[A-G]/, ""));
    const want = n === 4 ? [0, 1, 2, 3] : n === 12 ? [...Array(12).keys()].map((i) => i + 1) : [];
    if (want.length === 0) for (let v = -(n - 1) / 2; v <= (n - 1) / 2; v++) want.push(v);
    const levels = rows.map((r) => r[0]).sort((a, b) => a - b);
    if (levels.join() !== want.join()) fail(`D.5: ${name} has levels ${levels.join()}`);
    let kraft = 0;
    const codes = new Set();
    for (const [, len, code] of rows) {
      if (len < 1 || len > 24 || code >= 2 ** len) fail(`D.5: ${name} code ${code}/${len}`);
      kraft += 2 ** -len;
      codes.add(code.toString(2).padStart(len, "0"));
    }
    if (Math.abs(kraft - 1) > 1e-12) fail(`D.5: ${name} is not a complete code (${kraft})`);
    for (const c of codes) for (let k = 1; k < c.length; k++) if (codes.has(c.slice(0, k))) fail(`D.5: ${name} prefix`);
  }
  if (tables.size !== 62) fail(`D.5: ${tables.size} tables`);
  return tables;
}

const rms6 = scaleTable("D.1.1", "D.1.2", 63);
const rms7 = scaleTable("D.1.2", "D.2 ", 125);
const lossy = stepTable("D.2.1", "D.2.2");
const lossless = stepTable("D.2.2", "D.3");
const joint = jointTable();
const fir = firTable();
const huff = huffmanTables();
// Cross-checks against the printed text, by hand: D.1.1 row 40 = 31623, D.1.2 row 124 = 8317638,
// D.2.1 row 11 = 146801, D.3 row 128 = 39.8107, D.8 row 255 non-perfect = -1.788828894e-02.
if (rms6[40] !== 31623 || rms7[124] !== 8317638 || lossy[11] !== 146801 || joint[128] !== 39.8107) fail("spot");
if (fir[1][255] !== -1.788828894e-2) fail("spot D.8");

const list = (v, per, fmt) => {
  const out = [];
  for (let i = 0; i < v.length; i += per) out.push(`    ${v.slice(i, i + per).map(fmt).join(", ")},`);
  return out.join("\n");
};
const float = (x) => x.toExponential(9).replace(/\.?0+e/, "e").replace("e+", "e");
const o = [];
o.push("//! Tables of ETSI TS 102 114 V1.6.1, Annex D, generated by `gen_tables.mjs` from the standard's text. Do not");
o.push("//! edit by hand; run the script (its first lines say how) and commit both.");
o.push("#![allow(clippy::unreadable_literal, clippy::excessive_precision)]");
o.push("");
o.push("/// D.1.1: 6-bit scale factor quantization (index 63 is invalid).");
o.push(`pub const RMS6: [u32; ${rms6.length}] = [\n${list(rms6, 12, String)}\n];`);
o.push("/// D.1.2: 7-bit scale factor quantization (indices 125 to 127 are invalid).");
o.push(`pub const RMS7: [u32; ${rms7.length}] = [\n${list(rms7, 12, String)}\n];`);
o.push("/// D.2.1: lossy quantization step size x 2^22, by ABITS.");
o.push(`pub const STEP_LOSSY: [u32; 27] = [\n${list(lossy, 12, String)}\n];`);
o.push("/// D.2.2: lossless quantization step size x 2^22, by ABITS.");
o.push(`pub const STEP_LOSSLESS: [u32; 27] = [\n${list(lossless, 12, String)}\n];`);
o.push("/// D.3: scale factors for joint intensity coding.");
o.push(`pub const JOINT_SCALE: [f32; 129] = [\n${list(joint, 8, float)}\n];`);
const firNames = [
  ["QMF_PERFECT", "32-band interpolation, perfect reconstruction"],
  ["QMF_LOSSY", "32-band interpolation, non-perfect reconstruction"],
  ["LFE_FIR_64", "LFE interpolation by 64"],
  ["LFE_FIR_128", "LFE interpolation by 128"],
];
firNames.forEach(([n, what], c) => {
  o.push(`/// D.8: ${what}.`);
  o.push(`pub const ${n}: [f32; 512] = [\n${list(fir[c], 6, float)}\n];`);
});
o.push("");
o.push("/// One Huffman code: the quantization level (or ABITS), the code's length in bits, the code.");
o.push("pub type Code = (i16, u8, u32);");
for (const [name, rows] of huff) {
  o.push(`/// D.5: table ${name}.`);
  o.push(`pub const ${name}: [Code; ${rows.length}] = [\n${list(rows, 6, (r) => `(${r[0]}, ${r[1]}, ${r[2]})`)}\n];`);
}
process.stdout.write(`${o.join("\n")}\n`);
