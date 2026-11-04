import { expect } from "@playwright/test";
import { instance } from "../src/test/fixtures";
import { audit } from "./scene";

// Instances: library-guard banner, re-arm, gate reason, settings groups. Targets: undetermined
// subtitles, quality rules, hunt policy.
const radarr = instance({
  last_sync: {
    at: 1_800_000_000 - 600,
    ok: true,
    error: null,
    report: { held: { returned: 12, stored: 1840 } },
  } as never,
  setup_change: { at: 1_800_000_000 - 900, pending: true, given_up: 14 },
  health: {
    errors: 1,
    warnings: 2,
    gate: true,
    gate_reason: "download_client",
    first: "Download client unavailable: qBittorrent is not reachable at the configured address.",
  },
});
const sonarr = instance({
  id: 2,
  kind: "sonarr",
  name: "Sonarr",
  health: {
    errors: 0,
    warnings: 1,
    gate: true,
    gate_reason: "other",
    first: "Indexers unavailable due to failures",
  } as never,
});

const overrides = () => ({
  "GET /instances": [radarr, sonarr],
  "GET /instances/{id}": ({ url }: { url: URL }) => (url.pathname.endsWith("/2") ? sonarr : radarr),
});

audit("instances", overrides, [
  {
    name: "list",
    route: "/instances",
    expect: (p) => expect(p.getByRole("heading", { name: "Instances" })).toBeVisible(),
  },
  {
    name: "held library banner",
    route: "/instances/1",
    expect: (p) => expect(p.getByRole("button", { name: "Apply it now" })).toBeVisible(),
  },
  {
    name: "overview",
    route: "/instances/1",
    expect: (p) => expect(p.getByRole("button", { name: /Re-arm 14 items/ })).toBeVisible(),
    dialog: { open: (p) => p.getByRole("button", { name: /Re-arm 14 items/ }).click() },
  },
  {
    name: "overview gate other",
    route: "/instances/2",
    expect: (p) => expect(p.getByText(/held back/).first()).toBeVisible(),
  },
  {
    name: "settings",
    route: "/instances/1?tab=settings",
    expect: (p) => expect(p.getByText(/queue/i).first()).toBeVisible(),
  },
  {
    name: "settings queue group",
    route: "/instances/1?tab=settings",
    act: async (p) => {
      await p.getByText("Downloads without progress").first().scrollIntoViewIfNeeded();
    },
    expect: (p) => expect(p.getByText("Downloads without progress").first()).toBeVisible(),
  },
  { name: "assignments", route: "/instances/1?tab=assignments" },
  { name: "preflight", route: "/instances/1?tab=preflight" },
  { name: "edit connection", route: "/instances/1?edit=1" },
]);

audit("targets", () => ({}), [
  { name: "list", route: "/targets" },
  {
    name: "editor",
    route: "/targets/1",
    expect: (p) => expect(p.getByLabel("Unclear subtitles").first()).toBeVisible(),
  },
  { name: "new", route: "/targets/new" },
]);
