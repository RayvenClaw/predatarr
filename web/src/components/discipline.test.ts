import { describe, expect, it } from "vitest";

// The design system's limits (docs/design/DESIGN.md), checked in every stylesheet: two radii,
// two elevations and no type below the scale's floor. Vitest blanks CSS imports and the project
// has no Node types, so read them from disk.
const fs = (await import(/* @vite-ignore */ `node:${"fs"}`)) as {
  readdirSync: (path: string, options: { recursive: true }) => string[];
  readFileSync: (path: string, encoding: "utf8") => string;
};
// Relative to web/, where vitest runs.
const files = fs
  .readdirSync("src", { recursive: true })
  .filter((f) => f.endsWith(".css"))
  .map((f) => ({ name: f, css: fs.readFileSync(`src/${f}`, "utf8") }));

/** Every value a property is given in `css`, with the file it came from. */
function values(property: string) {
  return files.flatMap(({ name, css }) =>
    [...css.matchAll(new RegExp(`(?<![-\\w])${property}:\\s*([^;}]+)`, "g"))].map((m) => ({
      name,
      value: (m[1] ?? "").trim(),
    })),
  );
}

describe("the stylesheets", () => {
  it("find the files", () => expect(files.length).toBeGreaterThan(20));

  it("use three radii (marks, panels, dialogs), plus round shapes", () => {
    // Corner lists like `0 0 var(--radius) 0` pass; 1px and 2px are marks (chart bars), not corners.
    const allowed =
      /^((var\(--radius(-sm|-lg)?\)|0) ?)+$|^(50%|999px|1px|2px|inherit|var\(--media-[\w-]+, [^)]+\))$/;
    const stray = values("border-radius").filter((v) => !allowed.test(v.value));
    expect(stray).toEqual([]);
  });

  it("use two elevations: a menu's and a dialog's", () => {
    const allowed = /^(none|var\(--shadow-(sm|lg)\)|var\(--ring\)|inset [^;]*|0 0 0 [^;]*)$/;
    const stray = values("box-shadow").filter((v) => !allowed.test(v.value.replace(/\s+/g, " ")));
    expect(stray).toEqual([]);
  });

  it("set no text below the scale's floor of 0.75rem", () => {
    const small = values("font-size").filter(({ value }) => {
      const m = /^([\d.]+)(px|rem)$/.exec(value);
      return m && (m[2] === "px" ? Number(m[1]) / 16 : Number(m[1])) < 0.75;
    });
    expect(small).toEqual([]);
  });

  it("take every size from the scale an em, or the player's own", () => {
    const stray = values("font-size").filter(
      ({ value }) =>
        !/^(var\(--fs-(xs|sm|md|lg|xl|2xl|3xl)\)|inherit|0|0\.75rem|0\.8125rem|1rem)$/.test(
          value,
        ) &&
        !/^[\d.]+em$/.test(value) &&
        !/^(var\(--(media|cue)-|calc\(|max\()/.test(value),
    );
    expect(stray).toEqual([]);
  });
});
