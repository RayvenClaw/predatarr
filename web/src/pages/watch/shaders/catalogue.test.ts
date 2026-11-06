import { afterEach, describe, expect, it } from "vitest";
import { loadChoice, OFF, PRESETS, saveChoice } from "./catalogue";
import { parseHooks } from "./hook";
import { plan } from "./plan";
import { FILES } from "./shaderEngine";

// The shipped files as text. In tests a `?url` import is the file's path under the web root.
const TEXTS: Record<string, string> = import.meta.glob("./glsl/**/*", {
  query: "?raw",
  import: "default",
  eager: true,
});
function read(url: string): string {
  const key = url.replace(/^\/src\/pages\/watch\/shaders\//, "./").replace(/\?.*$/, "");
  const text = TEXTS[key];
  if (text === undefined) throw new Error(`no shipped file ${url}`);
  return text;
}

afterEach(() => localStorage.clear());

describe("presets", () => {
  it("are off unless picked, and remembered per release", () => {
    expect(loadChoice("r1")).toBe(OFF);
    saveChoice("r1", "a4k-a");
    expect(loadChoice("r1")).toBe("a4k-a");
    expect(loadChoice("r2")).toBe(OFF);
    saveChoice("r1", OFF);
    expect(loadChoice("r1")).toBe(OFF);
    expect(localStorage.getItem("predatarr.watch.shader.v1")).toBe("{}");
  });

  it("ignore a stored value that is not a preset", () => {
    localStorage.setItem("predatarr.watch.shader.v1", JSON.stringify({ r1: "evil", r2: "fsr" }));
    expect(loadChoice("r1")).toBe(OFF);
    expect(loadChoice("r2")).toBe("fsr");
    localStorage.setItem("predatarr.watch.shader.v1", "not json");
    expect(loadChoice("r2")).toBe(OFF);
  });

  it("keep the newest 200 picks", () => {
    for (let i = 0; i < 205; i++) saveChoice(`r${i}`, "cas");
    expect(loadChoice("r0")).toBe(OFF);
    expect(loadChoice("r204")).toBe("cas");
  });

  it("every preset has files, and the menu lists each one once", () => {
    expect(new Set(PRESETS.map((p) => p.id)).size).toBe(PRESETS.length);
    for (const p of PRESETS) expect(FILES[p.id]?.length).toBeGreaterThan(0);
    expect(Object.keys(FILES).sort()).toEqual(PRESETS.map((p) => p.id).sort());
  });

  // The shipped files, as the runner reads them: each parses, and every preset plans for the film
  // and screen sizes people watch at (a texture it reads but nothing made would be skipped).
  it.each(PRESETS.map((p) => p.id))("%s parses and plans at common sizes", (id) => {
    const passes = (FILES[id] ?? []).flatMap((f) => parseHooks(read(f.url), f.defines));
    expect(passes.length).toBeGreaterThan(0);
    for (const [native, output] of [
      [
        { w: 1920, h: 1080 },
        { w: 3840, h: 2160 },
      ],
      [
        { w: 1920, h: 1080 },
        { w: 2560, h: 1440 },
      ],
      [
        { w: 1280, h: 720 },
        { w: 1920, h: 1080 },
      ],
      [
        { w: 1920, h: 1080 },
        { w: 1920, h: 1080 },
      ],
      [
        { w: 1920, h: 1080 },
        { w: 640, h: 360 },
      ],
    ] as const) {
      const out = plan(passes, native, output);
      // Something always runs for a preset at a screen larger than the film.
      if (output.w > native.w) expect(out.steps.length).toBeGreaterThan(0);
      for (const s of out.steps) {
        const pass = passes[s.pass];
        for (const b of pass?.binds ?? []) {
          const name = b === "HOOKED" ? s.hooked : b;
          expect(s.inputs.some((i) => i.name === name)).toBe(true);
        }
      }
    }
  });

  it("Anime4K A upscales a 1080p film to a 4K screen with its x2 network", () => {
    const passes = (FILES["a4k-a"] ?? []).flatMap((f) => parseHooks(read(f.url)));
    const out = plan(passes, { w: 1920, h: 1080 }, { w: 3840, h: 2160 });
    expect(out.final.size).toEqual({ w: 3840, h: 2160 });
    // On a 1440p screen it upscales and then fits the screen (AutoDownscalePre).
    const qhd = plan(passes, { w: 1920, h: 1080 }, { w: 2560, h: 1440 });
    expect(qhd.final.size).toEqual({ w: 2560, h: 1440 });
    // At the film's own size only the restore runs.
    const same = plan(passes, { w: 1920, h: 1080 }, { w: 1920, h: 1080 });
    expect(same.final.size).toEqual({ w: 1920, h: 1080 });
    expect(same.steps.every((s) => !passes[s.pass]?.desc.includes("Upscale"))).toBe(true);
  });

  it("ship with their licences", () => {
    expect(read("/src/pages/watch/shaders/glsl/anime4k/LICENSE")).toContain("MIT License");
    for (const f of Object.values(FILES).flat()) {
      const text = read(f.url);
      expect(text.slice(0, 2000)).toMatch(
        /MIT License|Permission is hereby granted|public domain|Written for predatarr/,
      );
    }
  });
});
