import { expect, type Page } from "@playwright/test";
import { audit } from "./scene";
import { fake } from "./synth";

// Downloads (queue entries, actions, no-progress chip), Indexers, Library / NZB library, Dashboard.
const entries = () => {
  const e = fake<any[]>("GET", "/queue/entries");
  return e.map((x, i) => ({ ...x, no_progress: i !== 1, dismissed: false }));
};
audit("downloads", () => ({ "GET /queue/entries": entries() }), [
  {
    name: "downloads",
    route: "/downloads",
    expect: (p) => expect(p.getByRole("heading", { name: "Downloads" }).first()).toBeVisible(),
  },
  { name: "no progress filter", route: "/downloads?no_progress=1" },
  { name: "claims", route: "/downloads/claims" },
]);

audit("indexers", () => ({}), [
  {
    name: "list",
    route: "/indexers",
    expect: (p) => expect(p.getByRole("heading", { name: "Indexers" }).first()).toBeVisible(),
  },
  { name: "search", route: "/indexers/search" },
  { name: "requests", route: "/indexers/requests" },
  {
    name: "clients keys",
    route: "/indexers/clients",
    expect: (p) => expect(p.getByText("Client keys").first()).toBeVisible(),
  },
  { name: "sync", route: "/indexers/sync" },
  { name: "filter", route: "/indexers/filter" },
  { name: "stats", route: "/indexers/stats" },
  { name: "cache", route: "/indexers/cache" },
  { name: "titles", route: "/titles" },
  { name: "smart indexing", route: "/smart-indexing" },
]);

// A saved NZB's lesser actions sit in its row's More menu.
const moreButton = (p: Page) => p.getByRole("button", { name: /^More actions for/ }).first();
const more = (p: Page) => expect(moreButton(p)).toBeVisible();
async function fromMore(p: Page, item: string) {
  await moreButton(p).click();
  await p.getByRole("menuitem", { name: item }).click();
}

audit("library", () => ({}), [
  { name: "dashboard", route: "/" },
  { name: "library", route: "/library" },
  { name: "library title", route: "/library/1" },
  {
    name: "nzb library",
    route: "/nzb-library",
    expect: (p) => expect(p.getByRole("heading", { name: /NZB library/i }).first()).toBeVisible(),
  },
  {
    name: "suggest names",
    route: "/nzb-library",
    expect: (p) => expect(p.getByRole("button", { name: "Suggest names" })).toBeVisible(),
    dialog: { open: (p) => p.getByRole("button", { name: "Suggest names" }).click() },
  },
  {
    name: "own nzb dialog",
    route: "/nzb-library",
    expect: (p) => expect(p.getByRole("button", { name: "Play your own NZB" })).toBeVisible(),
    dialog: { open: (p) => p.getByRole("button", { name: "Play your own NZB" }).click() },
  },
  {
    name: "send dialog",
    route: "/nzb-library",
    expect: more,
    dialog: { open: (p) => fromMore(p, "Send…") },
  },
  {
    name: "move dialog",
    route: "/nzb-library",
    expect: more,
    dialog: { open: (p) => fromMore(p, "Move…") },
  },
  {
    name: "new folder dialog",
    route: "/nzb-library",
    expect: (p) => expect(p.getByRole("button", { name: "New folder" })).toBeVisible(),
    dialog: { open: (p) => p.getByRole("button", { name: "New folder" }).click() },
  },
  {
    name: "delete confirm",
    route: "/nzb-library",
    expect: more,
    dialog: { open: (p) => fromMore(p, "Delete…") },
  },
]);

audit("watch", () => ({}), [
  { name: "watch library entry", route: "/watch/library/1" },
  { name: "watch stream", route: "/watch/abc" },
  { name: "streams", route: "/streams" },
]);

audit("settings", () => ({}), [
  { name: "account", route: "/settings/account" },
  { name: "connections", route: "/settings/connections" },
  {
    name: "access users keys",
    route: "/settings/access",
    expect: (p) => expect(p.getByRole("heading", { name: "Users" })).toBeVisible(),
  },
  { name: "data", route: "/settings/data" },
  { name: "system", route: "/settings/system" },
  { name: "logs", route: "/logs" },
  { name: "discovery", route: "/discovery" },
]);
