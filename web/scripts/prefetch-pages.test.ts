import { describe, expect, it } from "vitest";
import { pagePrefetches, type Chunk } from "./prefetch-pages";

const chunk = (fileName: string, over: Partial<Chunk> = {}): Chunk => ({
  type: "chunk",
  fileName,
  isEntry: false,
  isDynamicEntry: false,
  imports: [],
  ...over,
});

describe("pagePrefetches", () => {
  it("prefetches every page's code and styles that the first load does not bring", () => {
    const css = (...f: string[]) => ({ importedCss: new Set(f) });
    const tags = pagePrefetches({
      "assets/index.js": chunk("assets/index.js", {
        isEntry: true,
        imports: ["assets/ui.js"],
        viteMetadata: css("assets/index.css"),
      }),
      "assets/ui.js": chunk("assets/ui.js", { viteMetadata: css("assets/ui.css") }),
      "assets/Findings.js": chunk("assets/Findings.js", {
        isDynamicEntry: true,
        imports: ["assets/ui.js", "assets/virtual.js"],
        viteMetadata: css("assets/Findings.css"),
      }),
      "assets/virtual.js": chunk("assets/virtual.js"),
      "assets/Logs.js": chunk("assets/Logs.js", { isDynamicEntry: true }),
      "assets/font.woff2": { type: "asset" },
    });
    expect(tags.map((t) => t.attrs?.href)).toEqual([
      "./assets/Findings.css",
      "./assets/Findings.js",
      "./assets/Logs.js",
      "./assets/virtual.js",
    ]);
    expect(tags[0]).toEqual({
      tag: "link",
      attrs: { rel: "prefetch", href: "./assets/Findings.css", crossorigin: "" },
      injectTo: "head",
    });
  });

  it("leaves out chunks that load on demand, with their styles, but keeps what pages share with them", () => {
    const css = (...f: string[]) => ({ importedCss: new Set(f) });
    const tags = pagePrefetches({
      "assets/index.js": chunk("assets/index.js", { isEntry: true }),
      "assets/Watch.js": chunk("assets/Watch.js", {
        name: "WatchPage",
        isDynamicEntry: true,
        imports: ["assets/shared.js"],
      }),
      "assets/Player.js": chunk("assets/Player.js", {
        name: "Player",
        isDynamicEntry: true,
        imports: ["assets/shared.js", "assets/hls.js"],
        viteMetadata: css("assets/Player.css"),
      }),
      "assets/lucide.js": chunk("assets/lucide.js", { name: "lucide", isDynamicEntry: true }),
      "assets/shaderEngine.js": chunk("assets/shaderEngine.js", {
        name: "shaderEngine",
        isDynamicEntry: true,
      }),
      "assets/shared.js": chunk("assets/shared.js"),
      "assets/hls.js": chunk("assets/hls.js"),
    });
    expect(tags.map((t) => t.attrs?.href)).toEqual(["./assets/Watch.js", "./assets/shared.js"]);
  });
});
