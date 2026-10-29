import { describe, expect, it } from "vitest";
import { fontPreloads } from "./preload-fonts";

describe("fontPreloads", () => {
  it("preloads the Latin Geist file only, below <base href>", () => {
    const tags = fontPreloads([
      "assets/index-BbE5oUQ3.js",
      "assets/geist-latin-wght-normal-BgDaEnEv.woff2",
      "assets/geist-latin-ext-wght-normal-DC-KSUi6.woff2",
      "assets/geist-cyrillic-wght-normal-BEAKL7Jp.woff2",
      "assets/geist-mono-latin-wght-normal-XN7g48iV.woff2",
    ]);
    expect(tags).toEqual([
      {
        tag: "link",
        attrs: {
          rel: "preload",
          href: "./assets/geist-latin-wght-normal-BgDaEnEv.woff2",
          as: "font",
          type: "font/woff2",
          // Fonts are fetched in CORS mode; a preload without it would be fetched twice.
          crossorigin: "",
        },
        injectTo: "head",
      },
    ]);
  });
});
