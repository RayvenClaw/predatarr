// @vitest-environment node
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { brotliDecompressSync, gunzipSync } from "node:zlib";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { precompress } from "./precompress.mjs";

describe("precompress", () => {
  let dir = "";
  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "precompress-"));
    mkdirSync(join(dir, "assets"));
  });
  afterEach(() => rmSync(dir, { recursive: true, force: true }));

  it("writes brotli and gzip copies that decompress to the original", () => {
    const js = "export const answer = 42;\n".repeat(200);
    writeFileSync(join(dir, "assets", "index-abc.js"), js);
    writeFileSync(join(dir, "favicon.svg"), `<svg>${"<g/>".repeat(400)}</svg>`);

    expect(precompress(dir).length).toBe(4);
    const file = join(dir, "assets", "index-abc.js");
    expect(gunzipSync(readFileSync(`${file}.gz`)).toString()).toBe(js);
    expect(brotliDecompressSync(readFileSync(`${file}.br`)).toString()).toBe(js);
    expect(existsSync(join(dir, "favicon.svg.br"))).toBe(true);
  });

  it("compresses the picture shaders' GLSL sources", () => {
    writeFileSync(
      join(dir, "assets", "fsr-abc.glsl"),
      "vec4 hook() { return vec4(0.0); }\n".repeat(100),
    );

    expect(precompress(dir).length).toBe(2);
    expect(existsSync(join(dir, "assets", "fsr-abc.glsl.br"))).toBe(true);
  });

  it("skips small files, binary formats and its own output", () => {
    writeFileSync(join(dir, "assets", "tiny.css"), "a{}");
    writeFileSync(join(dir, "assets", "font.woff2"), "x".repeat(4096));
    writeFileSync(join(dir, "assets", "big.css"), "a{color:red}\n".repeat(200));

    expect(precompress(dir).length).toBe(2);
    expect(existsSync(join(dir, "assets", "tiny.css.gz"))).toBe(false);
    expect(existsSync(join(dir, "assets", "font.woff2.gz"))).toBe(false);
    // A second run rewrites the same two files and never compresses a .gz or .br.
    expect(precompress(dir).length).toBe(2);
    expect(existsSync(join(dir, "assets", "big.css.gz.gz"))).toBe(false);
  });
});
