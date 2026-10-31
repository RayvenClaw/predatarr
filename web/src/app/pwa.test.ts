import { describe, expect, it } from "vitest";

// Vitest blanks HTML imports and the project has no Node types, so read from disk.
const fs = (await import(/* @vite-ignore */ `node:${"fs"}`)) as {
  readFileSync: {
    (path: string, encoding: "utf8"): string;
    (path: string): Uint8Array;
  };
};
// Relative to web/, where vitest runs.
const html = fs.readFileSync("index.html", "utf8");
const worker = fs.readFileSync("public/sw.js", "utf8");
const manifest = JSON.parse(fs.readFileSync("public/manifest.webmanifest", "utf8")) as {
  id: string;
  name: string;
  start_url: string;
  scope: string;
  display: string;
  icons: { src: string; sizes: string; type: string; purpose?: string }[];
};

/** Width and height from a PNG's header. */
function pngSize(path: string): string {
  const bytes = fs.readFileSync(path);
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  expect(view.getUint32(0)).toBe(0x89504e47);
  return `${view.getUint32(16)}x${view.getUint32(20)}`;
}

describe("the app manifest", () => {
  it("has what a browser asks of an installable app", () => {
    expect(manifest.name).toBe("predatarr");
    expect(manifest.display).toBe("standalone");
    const sizes = (purpose?: string) =>
      manifest.icons.filter((i) => i.purpose === purpose).map((i) => i.sizes);
    expect(sizes()).toEqual(["192x192", "512x512"]);
    expect(sizes("maskable")).toEqual(["192x192", "512x512"]);
  });

  it("works under any base path, so one build serves them all", () => {
    for (const url of [manifest.id, manifest.start_url, manifest.scope]) expect(url).toBe("./");
    for (const icon of manifest.icons) expect(icon.src).not.toMatch(/^\/|:/);
  });

  it("names icons that exist at their stated size", () => {
    for (const icon of manifest.icons) {
      expect(icon.type).toBe("image/png");
      expect(pngSize(`public/${icon.src}`)).toBe(icon.sizes);
    }
    expect(pngSize("public/apple-touch-icon.png")).toBe("180x180");
  });

  it("is linked from the page, below <base href>", () => {
    for (const tag of ['rel="manifest" href="./', 'rel="apple-touch-icon" href="./']) {
      expect(html).toContain(tag);
      expect(html.indexOf("<base href")).toBeLessThan(html.indexOf(tag));
    }
  });
});

describe("the service worker", () => {
  it("answers page loads and nothing else", () => {
    expect(worker).toContain('event.request.mode !== "navigate"');
    // Stores the offline page alone: what the API says must not outlive the session.
    expect(worker.match(/cache\.\w+\(/g)).toEqual(["cache.add("]);
    expect(worker).toContain("cache.add(OFFLINE)");
    expect(worker).not.toContain("/api");
  });
});
