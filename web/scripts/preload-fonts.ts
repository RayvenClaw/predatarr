// A Vite plugin: `<link rel="preload">` for the Latin Geist font in the built page. The browser
// otherwise finds the font only after it has fetched and parsed the stylesheet, and draws the
// first screen in a fallback face before swapping. The other subsets (Cyrillic, Vietnamese…) load
// on demand as before; their unicode-range keeps them off pages that do not use them.
import type { HtmlTagDescriptor, Plugin } from "vite";

/** The file the page's text uses first: Geist, Latin, the variable weight axis. */
const FONT = /^assets\/geist-latin-wght-normal-[\w-]+\.woff2$/;

/** The `<link>` tags for the font files among `files` (the bundle's output names). */
export function fontPreloads(files: string[]): HtmlTagDescriptor[] {
  return files
    .filter((f) => FONT.test(f))
    .map((f) => ({
      tag: "link",
      // Relative like every other asset URL: it resolves against <base href>.
      attrs: { rel: "preload", href: `./${f}`, as: "font", type: "font/woff2", crossorigin: "" },
      injectTo: "head",
    }));
}

export function preloadFonts(): Plugin {
  return {
    name: "predatarr:preload-fonts",
    transformIndexHtml: {
      order: "post",
      handler: (_html, ctx) => (ctx.bundle ? fontPreloads(Object.keys(ctx.bundle)) : []),
    },
  };
}
