import { describe, expect, it } from "vitest";

// Rules jsdom never applies (media queries, flex layout), checked in the stylesheets instead.
// Vitest blanks CSS imports and the project has no Node types, so read them from disk.
const fs = (await import(/* @vite-ignore */ `node:${"fs"}`)) as {
  readFileSync: (path: string, encoding: "utf8") => string;
};
// Relative to web/, where vitest runs.
const styles = fs.readFileSync("src/styles.css", "utf8");
const ui = fs.readFileSync("src/components/ui.module.css", "utf8");

/** What sits between the braces of the first `header {` in `css`, nested blocks included. */
function block(css: string, header: string) {
  const at = css.indexOf(`${header} {`);
  if (at < 0) throw new Error(`no "${header}" block`);
  const open = at + header.length + 1;
  let depth = 1;
  for (let i = open + 1; i < css.length; i++) {
    if (css[i] === "{") depth++;
    else if (css[i] === "}" && --depth === 0) return css.slice(open + 1, i);
  }
  throw new Error(`"${header}" is not closed`);
}

describe("reduced motion", () => {
  it("runs endless animations once instead of restarting them every frame", () => {
    const reset = block(styles, "@media (prefers-reduced-motion: reduce)");
    expect(reset).toContain("animation-duration: 0.01ms !important;");
    expect(reset).toContain("animation-iteration-count: 1 !important;");
  });
});

describe("focus rings", () => {
  // Vitest hands out a class name for any key of a CSS module, so a component test cannot
  // tell a missing or misspelt rule from a working one.
  it("show on a keyboard-focused menu item, inset so the scrolling menu cannot clip them", () => {
    const ring = block(ui, ".menuItem:focus-visible");
    expect(ring).toContain("outline: 2px solid var(--accent);");
    expect(ring).toContain("outline-offset: -2px;");
  });

  it("show on a focused tab panel, whatever the page's panel class says", () => {
    expect(block(ui, ".tabPanel:focus-visible")).toContain("outline: 2px solid var(--accent);");
  });
});

describe("icon buttons", () => {
  it("keep their width in a crowded flex row, such as a dialog header", () => {
    expect(block(ui, ".iconButton")).toContain("flex: none;");
  });
});

describe("fields on touch screens", () => {
  it("are 16px, so iOS does not zoom into them, the compact toolbar ones too", () => {
    const at = ui.indexOf("@media (pointer: coarse) {");
    const [selectors = "", body = ""] = block(ui, "@media (pointer: coarse)").split("{");
    expect(selectors.split(",").map((sel) => sel.trim())).toEqual(
      expect.arrayContaining([
        ".input",
        ".select",
        ".toolbar .input",
        ".toolbar .select",
        ".inline select",
      ]),
    );
    expect(body).toContain("font-size: 1rem;");
    // As specific as the compact rules, so it wins only by coming after them.
    for (const compact of [".toolbar .input,", ".inline select {"]) {
      expect(ui.indexOf(compact)).toBeLessThan(at);
    }
  });
});
