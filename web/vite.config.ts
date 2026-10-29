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
  build: { outDir: "dist", sourcemap: false },
  test: {
    environment: "jsdom",
    setupFiles: ["src/test/setup.ts"],
    // Tests run the compiled components, as shipped. The first test that renders a whole page
    // compiles it and everything it imports, which under a parallel run can take a few seconds.
    testTimeout: 10_000,
  },
});
