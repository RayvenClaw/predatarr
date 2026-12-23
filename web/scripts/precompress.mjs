// Writes brotli and gzip copies next to the built GUI's text files, so the server sends them as
// they are (ServeDir's precompressed variants) instead of compressing on every request. Node's own
// zlib only, no dependency. Runs after `vite build` in the image (Dockerfile):
//
//   node scripts/precompress.mjs dist

import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { argv, exit } from "node:process";
import { pathToFileURL } from "node:url";
import { brotliCompressSync, constants, gzipSync } from "node:zlib";

/** Images and fonts are compressed already; index.html is served from memory. Shader sources
 * (`.glsl`, the watch page's picture shaders) and licenses.txt are text and shrink to a third. */
const TEXT = /\.(js|css|svg|glsl|txt)$/;
/** Smaller files gain too little to be worth a second copy. */
const MIN_BYTES = 1024;

/** Compresses every text file under `dir`; returns the paths written. */
export function precompress(dir) {
  const written = [];
  for (const entry of readdirSync(dir, { recursive: true, withFileTypes: true })) {
    if (!entry.isFile() || !TEXT.test(entry.name)) continue;
    const path = join(entry.parentPath, entry.name);
    const raw = readFileSync(path);
    if (raw.length < MIN_BYTES) continue;
    const variants = [
      [
        ".br",
        brotliCompressSync(raw, {
          params: {
            [constants.BROTLI_PARAM_QUALITY]: constants.BROTLI_MAX_QUALITY,
            [constants.BROTLI_PARAM_SIZE_HINT]: raw.length,
          },
        }),
      ],
      [".gz", gzipSync(raw, { level: 9 })],
    ];
    for (const [ext, data] of variants) {
      if (data.length >= raw.length) continue;
      writeFileSync(path + ext, data);
      written.push(path + ext);
    }
  }
  return written;
}

if (argv[1] && import.meta.url === pathToFileURL(resolve(argv[1])).href) {
  if (argv.length !== 3) {
    console.error("usage: node scripts/precompress.mjs <dir>");
    exit(2);
  }
  console.log(`precompress: wrote ${precompress(argv[2]).length} files`);
}
