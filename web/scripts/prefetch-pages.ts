// A Vite plugin: `<link rel="prefetch">` in the built page for every page's code and styles. The
// browser fetches them into its cache once the page has loaded, at idle priority, and applies
// nothing: a later visit to a page parses its code from the cache instead of waiting for the
// network. (Importing the chunks ahead instead would also add every page's stylesheet to the
// document at once, which tripled the style work of each scrolled frame on Findings.) Browsers
// skip prefetches when asked to save data; Safari has none, and loads a page on hover instead.
import type { HtmlTagDescriptor, Plugin } from "vite";

/** What the plugin reads of an output chunk (rolldown's OutputChunk, with Vite's metadata). */
export interface Chunk {
  type: "chunk";
  fileName: string;
  /** The chunk's name: the module it was split out for, e.g. `Player`. */
  name?: string;
  isEntry: boolean;
  isDynamicEntry: boolean;
  imports: string[];
  viteMetadata?: { importedCss: Set<string> };
}

/**
 * Chunks that are loaded on demand and never prefetched: heavy, and wanted by few visitors. The video
 * player (Video.js, hls.js and the skin's styles, about 250 kB gzipped) is fetched by the watch page
 * itself while the stream is being prepared; the icon library (`lucide`, about 170 kB gzipped) by the
 * NZB Library once a folder shows one of its icons or the picker opens; the picture shader runner
 * (`shaderEngine`) by the player once a viewer picks a shader, which few do.
 */
export const ON_DEMAND = new Set(["Player", "lucide", "shaderEngine"]);

/** The `<link>` tags for the files of the lazily loaded pages that the entry does not load. */
export function pagePrefetches(
  bundle: Record<string, Chunk | { type: "asset" }>,
): HtmlTagDescriptor[] {
  const chunks = Object.values(bundle).filter((c): c is Chunk => c.type === "chunk");
  const byName = new Map(chunks.map((c) => [c.fileName, c]));
  /** A chunk's file, its static imports' files, and their styles. */
  const closure = (roots: Chunk[]) => {
    const files = new Set<string>();
    const walk = (c: Chunk | undefined) => {
      if (!c || files.has(c.fileName)) return;
      files.add(c.fileName);
      for (const css of c.viteMetadata?.importedCss ?? []) files.add(css);
      for (const i of c.imports) walk(byName.get(i));
    };
    roots.forEach(walk);
    return files;
  };
  const loaded = closure(chunks.filter((c) => c.isEntry));
  const wanted = chunks.filter((c) => c.isDynamicEntry && !ON_DEMAND.has(c.name ?? ""));
  const pages = [...closure(wanted)].filter((f) => !loaded.has(f));
  return pages.sort().map((f) => ({
    tag: "link",
    // crossorigin as the module scripts and stylesheets are fetched: a prefetch in another mode
    // would sit in the cache unused. Relative like every asset URL: it resolves against <base>.
    attrs: { rel: "prefetch", href: `./${f}`, crossorigin: "" },
    injectTo: "head",
  }));
}

export function prefetchPages(): Plugin {
  return {
    name: "predatarr:prefetch-pages",
    apply: "build",
    transformIndexHtml: {
      order: "post",
      handler: (_html, ctx) =>
        ctx.bundle ? pagePrefetches(ctx.bundle as unknown as Record<string, Chunk>) : [],
    },
  };
}
