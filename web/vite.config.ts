import babel from "@rolldown/plugin-babel";
import react, { reactCompilerPreset } from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";
import { preloadFonts } from "./scripts/preload-fonts.ts";
import { prefetchPages } from "./scripts/prefetch-pages.ts";

export default defineConfig({
  plugins: [
    react(),
    // Memoizes components and hooks at build time: a virtualized row, a card or a chart re-renders
    // only when what it reads changes, not with every scroll frame or live event of its page.
    babel({ presets: [reactCompilerPreset()] }),
    preloadFonts(),
    prefetchPages(),
  ],
  // Relative asset URLs resolve against <base href>, so one build works under any base path.
  base: "./",
  build: {
    outDir: "dist",
    sourcemap: false,
    // The video player chunk (Video.js and hls.js, about 800 kB, 250 kB gzipped) is loaded only by the
    // watch page and never prefetched; the default 500 kB warning would flag it on every build.
    chunkSizeWarningLimit: 900,
    rolldownOptions: {
      onLog(level, log, handler) {
        // React Compiler's runtime starts with a "use no memo" directive, which only means something to
        // the compiler, not in a bundle: the notice is noise.
        if (log.code === "MODULE_LEVEL_DIRECTIVE" && log.id?.includes("react-compiler-runtime"))
          return;
        handler(level, log);
      },
    },
  },
  test: {
    environment: "jsdom",
    setupFiles: ["src/test/setup.ts"],
    // Tests run the compiled components, as shipped. The first test that renders a whole page
    // compiles it and everything it imports, which on a busy runner can take over 10 s. Above
    // `asyncUtilTimeout` in src/test/setup.ts, or a failing query would end as a bare timeout.
    testTimeout: 30_000,
  },
});
