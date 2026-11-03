// Writes src/codec/eac3/tables.rs from the text of ATSC A/52:2012 (Annex E), as extracted from the
// public PDF with pdftotext -layout. The text is data: it is only matched with regular expressions.
//   docker run --rm --network none -u 0:0 -v <dir with a52.txt>:/s:ro,Z -v $PWD:/src:Z -w /src \
//     --entrypoint node predatarr-web-dev:local docs/specs/streaming-probe/eac3-tables.mjs /s/a52.txt \
//     src/codec/eac3/tables.rs
import { readFileSync, writeFileSync } from "node:fs";

const [input, output] = process.argv.slice(2);
const lines = readFileSync(input, "utf8").split("\n");

/** The lines after the table's title in the body (the list of tables names it first). */
function table(title, count) {
  const at = lines.findLastIndex((l) => l.includes(title));
  if (at < 0) throw new Error(`no ${title}`);
  return lines.slice(at + 1, at + 1 + count);
}
const fail = (what) => {
  throw new Error(what);
};

// Table E2.10: frmcplexpstr/frmchexpstr to the strategies of the six blocks (R = reuse = 0,
// D15 = 1, D25 = 2, D45 = 3, the codes of chexpstr).
const code = { R: 0, D15: 1, D25: 2, D45: 3 };
const frmexp = [];
for (const l of table("Table E2.10 Frame Exponent Strategy Combinations", 40)) {
  const m = l.match(/^\s+(\d+)\s+((?:(?:D15|D25|D45|R)\s+){5}(?:D15|D25|D45|R))\s*$/);
  if (m) frmexp[Number(m[1])] = m[2].split(/\s+/).map((s) => code[s]);
}
if (frmexp.length !== 32 || frmexp.some((r) => !r)) fail("E2.10");

// Table E2.11: the default spectral extension banding structure, by sub-band.
function flags(title, n) {
  const out = new Array(n).fill(null);
  for (const l of table(title, 40)) {
    const m = l.match(/^\s+(\d+)\s+([01])\s*$/);
    if (m && Number(m[1]) < n) out[Number(m[1])] = Number(m[2]);
  }
  return out;
}
const defspx = flags("Table E2.11 Default Spectral Extension Banding Structure", 17);
if (defspx.some((v) => v === null)) fail("E2.11");
// Table "E2.12" (the second of that number; E2.13 in the list of tables): sub-band 0 has no flag.
const defcpl = flags("Table E2.12 Default Coupling Banding Structure", 18);
defcpl[0] = 0;
if (defcpl.some((v) => v === null)) fail("E2.13");

// Table E3.1: hebaptab, in two columns of address and value.
const hebap = new Array(64).fill(null);
for (const l of table("Table E3.1 High Efficiency Bit Allocation Pointers", 40)) {
  const m = l.match(/^\s+(\d+)\s+(\d+)\s+(\d+)\s+(\d+)\s*$/);
  if (m) {
    hebap[Number(m[1])] = Number(m[2]);
    hebap[Number(m[3])] = Number(m[4]);
  }
}
if (hebap.some((v) => v === null)) fail("E3.1");

// Table E3.6: a and b of the remapping, by hebap 8 to 19, gain (1, 2, 4) and sign of x.
const s16 = (h) => {
  const v = parseInt(h, 16);
  return v >= 0x8000 ? v - 0x10000 : v;
};
const remap = {};
let hb = null;
for (const l of table("Table E3.6 Large Mantissa Inverse Quantization", 30)) {
  const m = l.match(/^\s*(\d+)?\s+x(≥|<)0\s+(.*)$/);
  if (!m) continue;
  if (m[1]) hb = Number(m[1]);
  const cells = m[3].trim().split(/\s+/).map((c) => (c === "N/A" ? null : s16(c)));
  if (cells.length !== 6) fail(`E3.6 row ${hb}`);
  remap[hb] ??= {};
  remap[hb][m[2] === "≥" ? "pos" : "neg"] = cells;
}
for (let h = 8; h <= 19; h++) if (!remap[h]?.pos || !remap[h]?.neg) fail(`E3.6 ${h}`);

// Table E3.13: the first transform coefficient of each spectral extension sub-band.
const spxband = new Array(18).fill(null);
for (const l of table("Table E3.13 Spectral Extension Band Table", 25)) {
  const m = l.match(/^\s+(\d+)\s+(\d+)(\s|$)/);
  if (m && Number(m[1]) < 18) spxband[Number(m[1])] = Number(m[2]);
}
if (spxband.some((v) => v === null)) fail("E3.13");

// Table E3.14: spxattentab.
const atten = new Array(32).fill(null);
for (const l of table("Table E3.14 Spectral Extension Attenuation Table", 40)) {
  const m = l.match(/^\s+(\d+)\s+(0\.\d+)\s+(0\.\d+)\s+(0\.\d+)\s*$/);
  if (m) atten[Number(m[1])] = [m[2], m[3], m[4]];
}
if (atten.some((v) => v === null)) fail("E3.14");

// Tables E4.1 to E4.7: the vectors of hebap 1 to 7.
const vq = [];
const sizes = [4, 8, 16, 32, 128, 256, 512];
for (let k = 1; k <= 7; k++) {
  const start = lines.findLastIndex((l) => l.includes(`Table E4.${k} VQ Table for hebap ${k}`));
  const rows = [];
  for (let i = start + 1; i < lines.length && rows.length < sizes[k - 1]; i++) {
    if (lines[i].includes("Table E4.")) break;
    const m = lines[i].match(/^\s*(\d+)\s+((?:0x[0-9a-f]{4}\s+){5}0x[0-9a-f]{4})\s*$/i);
    if (m) {
      if (Number(m[1]) !== rows.length) fail(`E4.${k} row ${m[1]}`);
      rows.push(m[2].split(/\s+/).map(s16));
    }
  }
  if (rows.length !== sizes[k - 1]) fail(`E4.${k}: ${rows.length} rows`);
  vq.push(rows);
}

const list = (a) => a.join(", ");
let rs = `//! Tables of ATSC A/52:2012 Annex E, written by docs/specs/streaming-probe/eac3-tables.mjs from the
//! standard's text. Do not edit by hand.
#![allow(clippy::unreadable_literal, clippy::excessive_precision, clippy::type_complexity)]

/// Table E2.10: the exponent strategy of each block (0 reuse, 1 D15, 2 D25, 3 D45) by frame strategy.
pub const FRAME_EXP: [[u8; 6]; 32] = [
${frmexp.map((r) => `    [${list(r)}],`).join("\n")}
];

/// Table E2.11: the default spectral extension banding structure, by sub-band.
pub const DEFAULT_SPX_BANDS: [bool; 17] = [${list(defspx.map((v) => v === 1))}];

/// Table E2.13 (printed as a second E2.12): the default coupling banding structure, by sub-band.
pub const DEFAULT_CPL_BANDS: [bool; 18] = [${list(defcpl.map((v) => v === 1))}];

/// Table E3.1: hebaptab.
pub const HEBAP: [u8; 64] = [${list(hebap)}];

/// Table E3.6: the remapping constants a and b, as 16-bit fractions, by hebap 8 to 19, for x >= 0 and
/// x < 0, each as (a, b) for the gains 1, 2 and 4; \`None\` where the table says N/A.
pub const REMAP: [[[Option<(i16, i16)>; 3]; 2]; 12] = [
${Object.keys(remap)
  .map(Number)
  .sort((a, b) => a - b)
  .map((h) => {
    const row = (c) =>
      `[${[0, 2, 4].map((i) => (c[i] === null ? "None" : `Some((${c[i]}, ${c[i + 1]}))`)).join(", ")}]`;
    return `    [${row(remap[h].pos)}, ${row(remap[h].neg)}], // hebap ${h}`;
  })
  .join("\n")}
];

/// Table E3.13: the first transform coefficient of each spectral extension sub-band (and of the end).
pub const SPX_BAND: [usize; 18] = [${list(spxband)}];

/// Table E3.14: spxattentab.
pub const SPX_ATTEN: [[f32; 3]; 32] = [
${atten.map((r) => `    [${r.map((v) => `${v}_f32`).join(", ")}],`).join("\n")}
];
`;
for (let k = 1; k <= 7; k++) {
  rs += `
/// Table E4.${k}: the vectors of hebap ${k}, as 16-bit fractions.
#[rustfmt::skip]
pub const VQ${k}: [[i16; 6]; ${sizes[k - 1]}] = [
${vq[k - 1].map((r) => `    [${list(r)}],`).join("\n")}
];
`;
}
writeFileSync(output, rs);
console.log(
  `E2.10 ${frmexp.length}, E3.1 ${hebap.length}, E3.6 ${Object.keys(remap).length}, E3.14 ${atten.length}, E4 ${vq.map((v) => v.length)}`,
);
