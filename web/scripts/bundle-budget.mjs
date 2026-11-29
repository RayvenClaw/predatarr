// Fails when the built GUI outgrows its size budget (scripts/bundle-budget.json), so a heavy
// dependency or an accidental import into the entry chunk shows up in the gate, not as a slow first
// load. Sizes are gzip, what the browser downloads. Node's own zlib only, no dependency. Runs after
// `vite build` (`pnpm run budget`, which leaves the type check to `pnpm run typecheck`):
//
//   node scripts/bundle-budget.mjs dist scripts/bundle-budget.json

import { readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { argv, exit } from "node:process";
import { pathToFileURL } from "node:url";
import { gzipSync } from "node:zlib";

const gz = (path) => gzipSync(readFileSync(path), { level: 9 }).length;

/** The files index.html loads before the first paint: the entry script, its preloads, stylesheets. */
function initialFiles(html) {
  const files = new Set();
  for (const tag of html.match(/<(?:script|link)\b[^>]*>/g) ?? []) {
    const href = /\b(?:src|href)="\.\/(assets\/[^"]+)"/.exec(tag)?.[1];
    if (!href) continue;
    const rel = /\brel="([^"]+)"/.exec(tag)?.[1];
    if (tag.startsWith("<script") || rel === "modulepreload" || rel === "stylesheet") {
      files.add(href);
    }
  }
  return files;
}

/** Gzip bytes per budget key for the build in `dir`. */
export function measure(dir) {
  const initial = initialFiles(readFileSync(join(dir, "index.html"), "utf8"));
  const sizes = {
    initialJs: 0,
    initialCss: 0,
    player: 0,
    iconLibrary: 0,
    largestPage: 0,
    totalJs: 0,
    totalCss: 0,
  };
  for (const entry of readdirSync(join(dir, "assets"), { withFileTypes: true })) {
    if (!entry.isFile() || !/\.(js|css)$/.test(entry.name)) continue;
    const size = gz(join(dir, "assets", entry.name));
    const isJs = entry.name.endsWith(".js");
    sizes[isJs ? "totalJs" : "totalCss"] += size;
    if (initial.has(`assets/${entry.name}`)) sizes[isJs ? "initialJs" : "initialCss"] += size;
    else if (isJs && entry.name.startsWith("Player-")) sizes.player += size;
    else if (isJs && entry.name.startsWith("lucide-")) sizes.iconLibrary += size;
    else if (isJs) sizes.largestPage = Math.max(sizes.largestPage, size);
  }
  return sizes;
}

/** One message per measure over its budget; a budget with no measure is also a failure. */
export function check(sizes, budgets) {
  const problems = [];
  for (const [key, max] of Object.entries(budgets)) {
    if (!(key in sizes)) problems.push(`${key}: no such measure`);
    else if (sizes[key] === 0) problems.push(`${key}: measured 0 bytes, the build layout changed`);
    else if (sizes[key] > max)
      problems.push(`${key}: ${sizes[key]} B gzip is over the ${max} B budget`);
  }
  return problems;
}

if (import.meta.url === pathToFileURL(resolve(argv[1] ?? "")).href) {
  const [dir = "dist", file = "scripts/bundle-budget.json"] = argv.slice(2);
  const sizes = measure(dir);
  const budgets = JSON.parse(readFileSync(file, "utf8"));
  for (const [key, size] of Object.entries(sizes)) {
    console.log(
      `${key.padEnd(12)} ${String(size).padStart(8)} B gzip  (budget ${budgets[key] ?? "none"})`,
    );
  }
  const problems = check(sizes, budgets);
  for (const p of problems) console.error(`over budget: ${p}`);
  exit(problems.length === 0 ? 0 : 1);
}
