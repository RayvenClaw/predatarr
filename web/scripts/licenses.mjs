// Writes licenses.txt into the built GUI: predatarr's own license and the license texts of every
// package and shader the bundle contains, which their licenses ask to travel with it. Runs after
// `vite build` in the image (Dockerfile); LICENSE is the repository's:
//
//   node scripts/licenses.mjs ../LICENSE dist/licenses.txt

import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { argv, exit } from "node:process";
import { fileURLToPath, pathToFileURL } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const SHADERS = join(HERE, "../src/pages/watch/shaders/glsl");
const FILE = /^(licen[cs]e|copying|notice|ofl)/i;
const RULE = "=".repeat(80);

const section = (title, text) => `${RULE}\n${title}\n${RULE}\n\n${text.trim()}\n`;

/** The license texts of a package: its own files, or the one kept in `extra` for it. */
export function licenseText(name, dir, extra = join(HERE, "licenses")) {
  const files = readdirSync(dir).filter((f) => FILE.test(f));
  if (files.length > 0) return files.map((f) => readFileSync(join(dir, f), "utf8")).join("\n\n");
  const kept = join(extra, `${name.replaceAll("/", "__")}.txt`);
  if (existsSync(kept)) return readFileSync(kept, "utf8");
  throw new Error(`${name} has no license file; add ${kept}`);
}

/** The comment a shader file starts with. */
export function leadingComment(source) {
  const lines = source.split("\n");
  const end = lines.findIndex((l) => !l.startsWith("//") || l.startsWith("//!"));
  return lines
    .slice(0, end < 0 ? lines.length : end)
    .map((l) => l.replace(/^\/\/ ?/, ""))
    .join("\n");
}

/** The whole document, from `pnpm licenses list --prod --json` and predatarr's own license. */
export function render(listed, own, extra) {
  const packages = Object.values(listed)
    .flat()
    .sort((a, b) => (a.name < b.name ? -1 : 1));
  if (packages.length === 0) throw new Error("pnpm lists no packages");
  const parts = [
    "predatarr, Copyright (C) 2026 the predatarr authors.\n" +
      "Free software under the GNU General Public License, version 3 only, WITHOUT ANY WARRANTY.\n" +
      "The license follows, then those of the third-party software in this web interface.\n" +
      "Those of the server's parts are in /licenses in the container image.\n",
    section("predatarr (GPL-3.0-only)", own),
    ...packages.map((p) =>
      section(
        `${p.name} (${p.license})`,
        p.paths.map((d) => licenseText(p.name, d, extra)).join("\n"),
      ),
    ),
    section("Anime4K (MIT)", readFileSync(join(SHADERS, "anime4k/LICENSE"), "utf8")),
    ...["anime4k/Anime4K_AutoDownscalePre_x2.glsl", "fsr.glsl", "cas.glsl"].map((f) =>
      section(f, leadingComment(readFileSync(join(SHADERS, f), "utf8"))),
    ),
  ];
  // The mark makes browsers read the names in UTF-8: the server sends text/plain without a charset.
  return `﻿${parts.join("\n")}`;
}

if (argv[1] && import.meta.url === pathToFileURL(resolve(argv[1])).href) {
  if (argv.length !== 4) {
    console.error("usage: node scripts/licenses.mjs <LICENSE> <out>");
    exit(2);
  }
  const listed = JSON.parse(
    execFileSync("pnpm", ["licenses", "list", "--prod", "--json"], { encoding: "utf8" }),
  );
  writeFileSync(argv[3], render(listed, readFileSync(argv[2], "utf8")));
}
