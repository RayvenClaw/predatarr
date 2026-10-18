import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [react()],
  // Relative asset URLs resolve against <base href>, so one build works under any base path.
  base: "./",
  build: { outDir: "dist", sourcemap: false },
  test: { environment: "jsdom", setupFiles: ["src/test/setup.ts"] },
});
