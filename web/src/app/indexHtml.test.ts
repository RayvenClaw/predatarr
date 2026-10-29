import { describe, expect, it } from "vitest";

// Vitest blanks HTML imports and the project has no Node types, so read it from disk.
const fs = (await import(/* @vite-ignore */ `node:${"fs"}`)) as {
  readFileSync: (path: string, encoding: "utf8") => string;
};
// Relative to web/, where vitest runs.
const html = fs.readFileSync("index.html", "utf8");

describe("index.html", () => {
  it("asks who is signed in while the app's code loads, as the app itself asks", () => {
    const tag = html.match(/<link rel="preload" href="\.\/api\/v1\/auth\/me"[^>]*>/)?.[0] ?? "";
    // The app's fetch (api/client.ts) uses the same URL below <base href>, mode "cors" and
    // credentials "same-origin": that is what `crossorigin="anonymous"` asks for. Anything else
    // and the browser fetches it twice.
    expect(tag).toContain('as="fetch"');
    expect(tag).toContain('crossorigin="anonymous"');
    // After <base href>, which the URL resolves against.
    expect(html.indexOf("<base href")).toBeLessThan(html.indexOf(tag));
  });
});
