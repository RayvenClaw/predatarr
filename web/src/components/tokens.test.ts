import { describe, expect, it } from "vitest";

// Vitest blanks CSS imports and the project has no Node types, so read styles.css from disk.
const fs = (await import(/* @vite-ignore */ `node:${"fs"}`)) as {
  readFileSync: (path: string, encoding: "utf8") => string;
};
// Relative to web/, where vitest runs.
const css = fs.readFileSync("src/styles.css", "utf8");

/** The custom properties a token block in styles.css sets, e.g. `:root {`. */
function tokens(selector: string): Record<string, string> {
  const start = css.indexOf(`${selector} {`);
  if (start < 0) throw new Error(`styles.css has no ${selector} block`);
  const body = css.slice(start, css.indexOf("}", start));
  return Object.fromEntries([...body.matchAll(/(--[\w-]+):\s*([^;]+);/g)].map((m) => [m[1], m[2]]));
}

const LUMA = [0.2126, 0.7152, 0.0722];

/** WCAG 2 relative luminance of a #rrggbb colour. */
const luminance = (hex: string) =>
  LUMA.reduce((sum, weight, i) => {
    const c = parseInt(hex.slice(1 + 2 * i, 3 + 2 * i), 16) / 255;
    return sum + weight * (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
  }, 0);

function contrast(a: string, b: string) {
  const [x, y] = [luminance(a), luminance(b)];
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
}

const THEMES = {
  light: tokens(":root"),
  "dark from the OS": tokens(':root:not([data-theme="light"])'),
  "dark picked": tokens(':root[data-theme="dark"]'),
};

describe.each(Object.entries(THEMES))("%s tokens", (_, theme) => {
  const token = (name: string) => {
    const value = theme[name];
    if (!value?.match(/^#[0-9a-f]{6}$/i)) throw new Error(`${name} is not a #rrggbb colour`);
    return value;
  };

  it("give text fields and selects an edge of 3:1 on every surface they sit on", () => {
    for (const surface of ["--surface", "--bg", "--surface-2"]) {
      expect(contrast(token("--border-control"), token(surface))).toBeGreaterThanOrEqual(3);
    }
  });

  it("draw the focus ring at 3:1 on a focused menu item's tint and on the plain surface", () => {
    for (const surface of ["--accent-soft", "--surface"]) {
      expect(contrast(token("--accent"), token(surface))).toBeGreaterThanOrEqual(3);
    }
  });

  it("dim the scrollbar gutter as the backdrop dims the page background", () => {
    const overlay = /^rgb\((\d+) (\d+) (\d+) \/ (\d+)%\)$/.exec(theme["--overlay"] ?? "");
    if (!overlay) throw new Error("--overlay is not rgb(r g b / a%)");
    const [r, g, b, alpha] = overlay.slice(1).map(Number) as [number, number, number, number];
    const channel = (hex: string, i: number) => parseInt(hex.slice(1 + 2 * i, 3 + 2 * i), 16);
    [r, g, b].forEach((over, i) => {
      const seen = (over * alpha + channel(token("--bg"), i) * (100 - alpha)) / 100;
      expect(Math.abs(channel(token("--overlay-over-bg"), i) - seen)).toBeLessThanOrEqual(1);
    });
  });

  it("keep secondary text at 4.5:1", () => {
    for (const surface of ["--surface", "--bg", "--surface-2"]) {
      expect(contrast(token("--text-muted"), token(surface))).toBeGreaterThanOrEqual(4.5);
    }
  });

  it("keep the accent readable as text, as a button and on its own tint", () => {
    for (const surface of ["--surface", "--bg", "--accent-soft"]) {
      expect(contrast(token("--accent-text"), token(surface))).toBeGreaterThanOrEqual(4.5);
    }
    expect(contrast(token("--accent-contrast"), token("--accent"))).toBeGreaterThanOrEqual(4.5);
    expect(contrast(token("--accent-contrast"), token("--accent-hover"))).toBeGreaterThanOrEqual(
      4.5,
    );
  });

  it("keep every status tone readable on its tint and on the surface", () => {
    for (const tone of ["ok", "warn", "danger", "info", "neutral"]) {
      expect(
        contrast(token(`--${tone}`), token(`--${tone}-bg`)),
        `${tone} on its tint`,
      ).toBeGreaterThanOrEqual(4.5);
      expect(
        contrast(token(`--${tone}`), token("--surface")),
        `${tone} on the surface`,
      ).toBeGreaterThanOrEqual(4.5);
    }
  });

  it("tell the page, a card and a field apart by tone", () => {
    // Not a WCAG pair, a design rule: the steps stay visible without a border.
    expect(luminance(token("--surface")) - luminance(token("--bg"))).not.toBe(0);
    expect(luminance(token("--surface-2")) - luminance(token("--surface"))).not.toBe(0);
  });
});

it("sets the same dark theme whether the OS asks for it or the user picks it", () => {
  expect(THEMES["dark from the OS"]).toEqual(THEMES["dark picked"]);
});
