// @vitest-environment node
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { randomBytes } from "node:crypto";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { check, measure } from "./bundle-budget.mjs";

const INDEX = `<!doctype html><html><head>
<script src="./theme.js"></script>
<script type="module" crossorigin src="./assets/index-AAA.js"></script>
<link rel="modulepreload" crossorigin href="./assets/vendor-BBB.js">
<link rel="stylesheet" crossorigin href="./assets/index-CCC.css">
<link rel="prefetch" href="./assets/FindingsPage-DDD.js" crossorigin="">
</head></html>`;

describe("bundle budget", () => {
  let dir = "";
  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "budget-"));
    mkdirSync(join(dir, "assets"));
    writeFileSync(join(dir, "index.html"), INDEX);
  });
  afterEach(() => rmSync(dir, { recursive: true, force: true }));

  // Random bytes do not compress, so the gzip size is about the byte count.
  const asset = (name, bytes) => writeFileSync(join(dir, "assets", name), randomBytes(bytes));

  it("counts what index.html loads as initial, the player and pages apart", () => {
    asset("index-AAA.js", 3000);
    asset("vendor-BBB.js", 2000);
    asset("index-CCC.css", 1000);
    asset("Player-EEE.js", 9000);
    asset("lucide-HHH.js", 7000);
    asset("FindingsPage-DDD.js", 4000);
    asset("SettingsPage-FFF.js", 6000);
    asset("FindingsPage-GGG.css", 500);
    const s = measure(dir);
    expect(s.initialJs).toBeGreaterThan(5000);
    expect(s.initialJs).toBeLessThan(5200);
    expect(s.initialCss).toBeGreaterThan(1000);
    expect(s.initialCss).toBeLessThan(1100);
    expect(s.player).toBeGreaterThan(9000);
    expect(s.iconLibrary).toBeGreaterThan(7000);
    expect(s.largestPage).toBeGreaterThan(6000);
    expect(s.largestPage).toBeLessThan(6100);
    expect(s.totalJs).toBeGreaterThan(31000);
    expect(s.totalCss).toBeGreaterThan(1500);
  });

  it("reports only the measures over their budget", () => {
    const sizes = { initialJs: 100, player: 500, totalJs: 900 };
    expect(check(sizes, { initialJs: 100, player: 499, totalJs: 1000 })).toEqual([
      "player: 500 B gzip is over the 499 B budget",
    ]);
  });

  it("fails a budget it cannot measure, so a changed build layout is not a silent pass", () => {
    expect(check({ initialJs: 0, player: 5 }, { initialJs: 10, player: 10, nope: 1 })).toEqual([
      "initialJs: measured 0 bytes, the build layout changed",
      "nope: no such measure",
    ]);
  });

  it("holds the committed budget file to measures it knows", () => {
    asset("index-AAA.js", 10);
    const budgets = JSON.parse(
      readFileSync(new URL("./bundle-budget.json", import.meta.url), "utf8"),
    );
    expect(Object.keys(budgets).filter((k) => !(k in measure(dir)))).toEqual([]);
  });
});
