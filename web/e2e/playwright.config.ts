import { defineConfig } from "@playwright/test";

// Run through compose.test.yaml (`ui` service) after the API E2E has
// populated the real Radarr/Sonarr stack.
export default defineConfig({
  testDir: ".",
  testMatch: "*.e2e.ts",
  timeout: 60_000,
  retries: 0,
  workers: 1,
  // The source is mounted read-only in the ui container.
  outputDir: "/tmp/playwright-results",
  reporter: "list",
  use: {
    baseURL: process.env.E2E_PREDATARR ?? "http://localhost:9797",
    trace: "off",
  },
});
