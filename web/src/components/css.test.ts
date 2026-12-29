import { describe, expect, it } from "vitest";
import { PHONE } from "../lib/hooks";

// Rules jsdom never applies (media queries, flex layout), checked in the stylesheets instead.
// Vitest blanks CSS imports and the project has no Node types, so read them from disk.
const fs = (await import(/* @vite-ignore */ `node:${"fs"}`)) as {
  readFileSync: (path: string, encoding: "utf8") => string;
};
// Relative to web/, where vitest runs.
const styles = fs.readFileSync("src/styles.css", "utf8");
const ui = fs.readFileSync("src/components/ui.module.css", "utf8");
const picker = fs.readFileSync("src/components/LanguagePicker.module.css", "utf8");
const search = fs.readFileSync("src/pages/indexers/Search.module.css", "utf8");
const findings = fs.readFileSync("src/pages/findings/Findings.module.css", "utf8");
const instances = fs.readFileSync("src/pages/instances/Instances.module.css", "utf8");
const settings = fs.readFileSync("src/pages/settings/Settings.module.css", "utf8");
const titles = fs.readFileSync("src/pages/titles/Titles.module.css", "utf8");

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

describe("controls beside each other", () => {
  it("draws a select's arrow itself, so it matches the menu buttons in the same toolbar", () => {
    expect(ui).toMatch(
      /appearance: none;\n\s+background:\n\s+linear-gradient\(45deg, transparent 50%, currentcolor 50%\)/,
    );
  });

  it("keeps that arrow on a disabled select, whose fill must not reset the image", () => {
    expect(block(ui, ".input:disabled,\n.select:disabled")).toContain("background-color:");
  });

  it("gives a bare select in a toolbar the width of its text, not the whole row", () => {
    expect(block(ui, ".toolbar > .select")).toContain("width: auto;");
  });

  it("lays many filters out in even columns, so none is left alone on a line", () => {
    const grid = block(ui, ".filterGrid");
    expect(grid).toContain("flex-basis: 100%;");
    expect(grid).toContain("auto-fit");
  });

  it("right-aligns numbers over the shared table's left-aligned cells", () => {
    expect(ui).toMatch(/\.num,\n\.table th\.num,\n\.table td\.num \{\n {2}text-align: right;/);
  });

  it("sets a card's long value under its label, not in the narrow value column", () => {
    expect(ui).toContain(".tableCards td.cellLong[data-label] {");
  });

  it("shades a table's cut side, so it reads as more to scroll to", () => {
    expect(block(ui, ".tableWrap")).toContain("no-repeat scroll");
  });
});

describe("the pages' own layouts", () => {
  it("hide Findings columns by the room beside the sidebar, not by the window", () => {
    expect(block(findings, ".tableCard")).toContain("container-type: inline-size;");
    expect(block(findings, "@container (max-width: 58.9rem)")).toContain(".col_hunt");
  });

  it("keep a library title's row inside the card: no negative margin", () => {
    expect(block(titles, ".item")).not.toContain("margin");
  });

  it("flow the overview's cards down columns, leaving no hole beside a short card", () => {
    expect(block(instances, ".overview")).toContain("columns: 22rem;");
    expect(block(instances, ".overview > *")).toContain("break-inside: avoid;");
  });

  it("break the week into even rows, never Sunday alone", () => {
    expect(block(instances, ".days")).toContain("repeat(4, max-content)");
  });

  it("keep a section's switch top right beside any summary", () => {
    expect(block(instances, ".sectionHead")).not.toContain("flex-wrap");
  });

  it("let a settings form run to a dialog's footer", () => {
    expect(block(settings, "dialog .form")).toContain("max-width: none;");
  });
});

describe("the manual search table", () => {
  it("keeps a row's actions on one line, or the column shrinks to one and every row is tall", () => {
    expect(block(search, ".actions")).not.toContain("flex-wrap");
  });

  it("right-aligns numbers over the shared table's left-aligned cells", () => {
    expect(block(search, ".tableScroll .table td.num")).toContain("text-align: right;");
  });

  it("keeps the rows scrolling under a sticky cell out of sight", () => {
    expect(block(search, ".tableScroll .table tbody tr:hover > .stickyEnd")).toContain(
      "var(--surface));",
    );
  });

  it("pins the title only where the box can spare it: on a phone it would fill the screen", () => {
    expect(block(search, "@container (min-width: 40rem)")).toContain("position: sticky;");
  });
});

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

  it("show on a language picker's active option, which has no focus of its own", () => {
    const ring = block(picker, ".active");
    expect(ring).toContain("outline: 2px solid var(--accent);");
    expect(ring).toContain("outline-offset: -2px;");
  });

  it("show on a focused tab panel, whatever the page's panel class says", () => {
    expect(block(ui, ".tabPanel:focus-visible")).toContain("outline: 2px solid var(--accent);");
  });
});

describe("modal dialogs", () => {
  it("dim the scrollbar gutter they cannot cover, and only that", () => {
    // Nothing paints into the root's gutter but the canvas colour; the image over it keeps
    // the page on --bg where a short body ends. Moving the sheet or backdrop by
    // calc(100% - 100vw) does nothing in Chromium, whose 100vw leaves a stable gutter out.
    const open = block(styles, "html:has(dialog[open])");
    expect(open).toContain("overflow: hidden;");
    expect(open).toContain(
      "background: linear-gradient(var(--bg), var(--bg)) no-repeat var(--overlay-over-bg);",
    );
    expect(block(styles, "html")).toContain("scrollbar-gutter: stable;");
  });
});

describe("icon buttons", () => {
  it("keep their width in a crowded flex row, such as a dialog header", () => {
    expect(block(ui, ".iconButton")).toContain("flex: none;");
  });
});

describe("field edges", () => {
  it("are drawn in the 3:1 control colour on the language picker too, as on text fields", () => {
    expect(block(ui, ".input,\n.select")).toContain("border: 1px solid var(--border-control);");
    expect(block(picker, ".control")).toContain("border: 1px solid var(--border-control);");
  });
});

describe("disabled fields", () => {
  it("look disabled, with text kept legible on their sunken fill", () => {
    // The field's own fill and text colour would otherwise hide the browser's disabled look.
    // tokens.test.ts holds --text-muted at 4.5:1 on --surface-2 in every theme.
    const off = block(ui, ".input:disabled,\n.select:disabled");
    expect(off).toContain("background-color: var(--surface-2);");
    expect(off).toContain("color: var(--text-muted);");
    expect(off).toContain("cursor: not-allowed;");
  });
});

describe("sticky save bars", () => {
  it.each([
    ["src/pages/instances/Instances.module.css", ".stickyBar"],
    ["src/pages/targets/Targets.module.css", ".saveBar"],
  ])("in %s keep a field reached with Tab clear of %s, and the bar where it is", (path, bar) => {
    const css = fs.readFileSync(path, "utf8");
    // The bar's height (trackSaveBarHeight), or one row of buttons in its padding and border
    // until measured, is what the scroll leaves clear, with room for the focus ring on top.
    expect(block(css, bar)).toContain("position: sticky;");
    expect(block(css, bar)).toMatch(/padding: var\(--sp-3\) var\(--(sp-4|pad-x)\);/);
    // The border is the shared panel's (ui.module.css `.panel`: a 1px solid var(--border) edge).
    expect(block(css, bar)).toMatch(/border: 1px solid var\(--border\);|composes: panel /);
    // On the controls the bar can cover, its parent's, but not its own: Chromium scrolls the
    // page by half a screen whenever one of those inside a reserved strip takes focus.
    const fields = block(
      css,
      `:has(> ${bar}) :is(a, button, input, select, textarea, [tabindex]):not(${bar} *)`,
    );
    expect(fields.replace(/\s+/g, " ").replace(/\( /g, "(").replace(/ \)/g, ")")).toContain(
      "scroll-margin-bottom: calc(var(--save-bar-h, calc(var(--control-h) + 2 * var(--sp-3) + 2px)) + var(--sp-4));",
    );
    expect(css).not.toMatch(/scroll-padding[a-z-]*:/);
  });
});

describe("fields on touch screens", () => {
  it("are 16px whatever their class says, so iOS does not zoom into them", () => {
    const global = fs.readFileSync("src/styles.css", "utf8");
    const rule = block(global, '  input:not([type="file"]),\n  select,\n  textarea');
    expect(rule).toContain("font-size: max(var(--fs-lg), 16px) !important;");
    const at = global.indexOf('  input:not([type="file"]),');
    expect(
      global
        .slice(0, at)
        .match(/@media[^{]*/g)
        ?.at(-1),
    ).toContain("(pointer: coarse)");
  });

  it("are 16px in the language picker too, whose search field is a plain input", () => {
    const at = picker.indexOf("@media (pointer: coarse) {");
    const touch = block(picker, "@media (pointer: coarse)");
    expect(block(touch, ".input")).toContain("font-size: 1rem;");
    // As specific as the field's own rule, so it wins only by coming after it.
    expect(picker.indexOf(".input {")).toBeLessThan(at);
  });
});

describe("paint cost", () => {
  it("keeps the phone's sticky top bar opaque instead of blurring the page under every frame", () => {
    const shell = fs.readFileSync("src/app/Shell.module.css", "utf8");
    const bar = block(block(shell, `@media ${PHONE}`), ".topbar");
    expect(bar).not.toContain("backdrop-filter");
    expect(bar).toContain("background: var(--surface);");
  });

  it("moves the skeletons' shine by transform, on the compositor", () => {
    expect(block(ui, ".skeleton::after")).toContain("animation: shimmer");
    expect(block(ui, "@keyframes shimmer")).toContain("transform: translateX(100%);");
    expect(ui).not.toContain("background-position");
  });

  it("lays out only the log lines and requests near the view", () => {
    for (const path of [
      "src/pages/logs/Logs.module.css",
      "src/pages/indexers/Requests.module.css",
    ]) {
      const css = fs.readFileSync(path, "utf8");
      const rule = block(css, path.includes("Logs") ? ".line" : ".row");
      expect(rule, path).toContain("content-visibility: auto;");
      expect(rule, path).toMatch(/contain-intrinsic-size: auto /);
    }
  });
});

describe("findings table", () => {
  const findings = fs.readFileSync("src/pages/findings/Findings.module.css", "utf8");

  it("is as wide as its columns' minimums, so the last column stays inside the row", () => {
    const scroller = block(findings, ".scroller");
    const cols = /--cols:([^;]+);/.exec(scroller)?.[1] ?? "";
    // A track is a fixed `Nrem` or `minmax(Nrem, …fr)`; its minimum is the first rem value.
    const tracks = [...cols.matchAll(/minmax\(([\d.]+)rem,[^)]*\)|([\d.]+)rem/g)];
    expect(tracks).toHaveLength(9);
    const sum = tracks.reduce((total, m) => total + Number(m[1] ?? m[2]), 0);
    expect(scroller).toContain(`--row-min: ${sum}rem;`);
  });

  it("keeps its tabs when the page runs past the window", () => {
    expect(block(findings, ".views")).toContain("flex: none;");
  });
});

describe("layouts that follow their own width", () => {
  // A tablet with the sidebar leaves these phone-narrow, which a viewport query cannot see.
  it.each([
    ["src/pages/targets/Targets.module.css", ".editor"],
    ["src/pages/library/Library.module.css", ".hero"],
  ])("%s %s is a size container its narrow rules query", (path, selector) => {
    const css = fs.readFileSync(path, "utf8");
    expect(block(css, selector)).toContain("container-type: inline-size;");
    expect(css).toMatch(/@container \(max-width: [\d.]+rem\)/);
  });
});

describe("help panels", () => {
  it("run as wide as the cards below them and cap only their text", () => {
    expect(block(ui, ".help")).not.toContain("max-width");
    expect(block(ui, ".helpBody")).toContain("max-width: 60rem;");
  });
});

describe("settings", () => {
  it("lays out the retention form its card refers to", () => {
    const css = fs.readFileSync("src/pages/settings/Settings.module.css", "utf8");
    expect(css).toContain(".retentionFields {");
    expect(css).toMatch(/\.schedule,\n\.retention \{/);
  });
});

describe("phone targets and wrapping (browser audit, web/e2e-mocked)", () => {
  it("lets a text-and-buttons row wrap, where .inline never does", () => {
    const wrap = block(ui, ".inlineWrap");
    expect(wrap).toContain("flex-wrap: wrap;");
  });

  it("gives breadcrumb links a 24px target", () => {
    expect(block(ui, ".crumbs a")).toContain("min-height: 1.5rem;");
  });

  it("grows page links to 32px on touch screens", () => {
    expect(styles).toMatch(/@media \(pointer: coarse\) \{\n {2}main a \{\n {4}min-height: 2rem;/);
  });

  it("wraps an unbroken release name inside the library card's two-line clamp", () => {
    const lib = fs.readFileSync("src/pages/library/Library.module.css", "utf8");
    expect(block(lib, ".cardTitle")).toContain("overflow-wrap: anywhere;");
  });

  it("breaks unbroken names on every screen and never lets a page zoom out past it", () => {
    const wrap = styles.slice(styles.indexOf("A name without a space to break at"));
    expect(block(wrap, "\nbody")).toContain("overflow-wrap: anywhere;");
    // A table's columns keep their words whole, but for the cards it becomes on a phone.
    expect(block(wrap, "\ntable")).toContain("overflow-wrap: break-word;");
    const viewport = /<meta\s+name="viewport"\s+content="([^"]*)"/.exec(
      fs.readFileSync("index.html", "utf8"),
    )?.[1];
    expect(viewport).toContain("minimum-scale=1");
    // Zooming in stays (WCAG 1.4.4).
    expect(viewport).not.toMatch(/maximum-scale|user-scalable/);
  });

  it("leaves it to a page's own class where the words in its table's cells break", () => {
    // Cells have the default above from their table. Said again for `.table td` it outranks the one
    // class of a column of release names: they did not break, and "Why" beside them was out of view.
    expect(ui).not.toMatch(/\.table td[^{}]*\{[^}]*overflow-wrap/);
  });

  it("keeps a count on its icon's corner in one piece", () => {
    const shell = fs.readFileSync("src/app/Shell.module.css", "utf8");
    expect(block(shell, ".navCount")).toContain("white-space: nowrap;");
  });
});
