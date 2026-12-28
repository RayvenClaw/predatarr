// Generates src/codec/dts/large_tables.rs from libavcodec/dcadata.c of FFmpeg 7.1.1: the two code books that
// ETSI TS 102 114 leaves out. The source is only split into numbers, and the script stops on a table of
// another size or a value out of range:
//   node src/codec/dts/gen_large_tables.mjs /path/to/ffmpeg-7.1.1/libavcodec/dcadata.c > src/codec/dts/large_tables.rs
import { readFileSync } from "node:fs";

const source = readFileSync(process.argv[2], "latin1");

function table(name, rows, columns, limit) {
  const from = source.indexOf(`${name})[`) >= 0 ? source.indexOf(`${name})[`) : source.indexOf(`${name}[`);
  if (from < 0) throw new Error(`no ${name}`);
  const body = source.slice(source.indexOf("= {", from) + 3, source.indexOf("};", from));
  const out = [...body.matchAll(/\{([^{}]*)\}/g)].map((m) => m[1].split(",").map((t) => Number(t.trim())));
  if (out.length !== rows) throw new Error(`${name}: ${out.length} rows`);
  for (const row of out) {
    if (row.length !== columns || row.some((v) => !Number.isInteger(v) || v < -limit || v >= limit)) {
      throw new Error(`${name}: ${row}`);
    }
  }
  return out;
}

const rust = (rows) => rows.map((r) => `    [${r.join(", ")}],\n`).join("");
const adpcm = table("ff_dca_adpcm_vb", 4096, 4, 32768);
const vq = table("ff_dca_high_freq_vq", 1024, 32, 128);

process.stdout.write(`//! The two code books ETSI TS 102 114 leaves out ("Due to its extensive size, this table is not included
//! here"). Extracted by \`gen_large_tables.mjs\` from FFmpeg 7.1.1 (libavcodec/dcadata.c); not edited by hand.
//! Copyright (C) 2004 Gildas Bazin, (c) 2006 Benjamin Larsson. LGPL-2.1-or-later, used here under GPL-3.0
//! (THIRD-PARTY.md).

/// D.10.1: the ADPCM prediction coefficients of each VQ index, times 2^13.
pub static ADPCM: [[i16; 4]; 4096] = [
${rust(adpcm)}];

/// D.10.2: the 32 subband samples of each high frequency VQ index, times 2^4.
pub static HIGH_FREQUENCY: [[i8; 32]; 1024] = [
${rust(vq)}];
`);
