import { defineConfig } from "@playwright/test";

// Mocked-API browser audits: real Chromium, the built GUI (DIST, default /dist) and a stand-in for
// /api/v1, so they need no running server. Kept apart from e2e/ because the CI `ui` run there
// targets the real stack. Run with docs/gui-audit.md's command (see run.sh).
export default defineConfig({
  testDir: ".",
  testMatch: "*.audit.ts",
  timeout: 120_000,
  retries: 0,
  workers: 1,
  outputDir: "/tmp/playwright-results",
  reporter: "list",
  use: {
    baseURL: "http://app.test",
    serviceWorkers: "block",
    trace: "off",
  },
});
