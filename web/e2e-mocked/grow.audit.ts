import { expect } from "@playwright/test";
import { audit } from "./scene";

// Why stuck, saved views, what a target change does, roles and the viewer's own app.
const title = (n: number, over = {}) => ({
  instance_id: 1,
  instance_name: "Sonarr",
  media: "series",
  title: n === 0 ? "Kite Club" : `A series with a fairly long name to wrap ${n}`,
  year: 2004,
  series_arr_id: n + 1,
  items: 29 - n,
  seasons: [1, 2],
  untagged: n === 0 ? 29 : 0,
  searches: 87,
  last_searched_at: 1_797_000_000,
  item_ids: [n + 1],
  ...over,
});
const STUCK = {
  total: 9279,
  causes: [
    { cause: "long_shot", blocked: false, items: 6100, titles: 210, searches: 41_000 },
    { cause: "no_dub", blocked: true, items: 2479, titles: 190, searches: 0 },
    { cause: "waiting", blocked: false, items: 600, titles: 80, searches: 900 },
    { cause: "looping", blocked: false, items: 54, titles: 3, searches: 162 },
    { cause: "profile_ignores_language", blocked: true, items: 12, titles: 4, searches: 3 },
  ],
  titles: [0, 1, 2].map((n) => title(n)),
  next_offset: 50,
};
const VIEWS = [
  {
    id: 1,
    name: "Anime without German",
    query: "status=violation&audio_lacks=deu",
    sidebar: true,
    dashboard: true,
  },
  { id: 2, name: "Loops", query: "hunt_state=looping", sidebar: true, dashboard: true },
];

audit("grow", () => ({ "GET /stuck": STUCK, "GET /views": VIEWS }), [
  { name: "stuck", route: "/stuck" },
  {
    name: "stuck loops",
    route: "/stuck?cause=looping",
    expect: (p) => expect(p.getByRole("link", { name: /Kite Club/ })).toBeVisible(),
    dialog: {
      open: (p) => p.getByRole("button", { name: /Set the audio language of Kite/ }).click(),
    },
  },
  { name: "stuck long shots", route: "/stuck?cause=long_shot" },
  {
    name: "findings view",
    route: "/findings?status=violation&audio_lacks=deu",
    expect: (p) => expect(p.getByRole("button", { name: /View: Anime/ })).toBeVisible(),
  },
  { name: "dashboard views", route: "/" },
  { name: "target change", route: "/targets/1" },
  { name: "item drawer", route: "/findings?item=1" },
  { name: "users", route: "/settings/access" },
]);

const FOLDERS = [
  { id: 1, name: "Films", parent_id: null, is_default: true, icon: null, image_version: null },
  { id: 2, name: "Kids", parent_id: null, is_default: false, icon: null, image_version: null },
];
const ENTRIES = Array.from({ length: 14 }, (_, i) => ({
  id: i + 1,
  name: `Some.Long.Release.Name.${2000 + i}.German.DL.1080p.BluRay.x264-GROUP`,
  folder_id: 1,
  saved_at: i,
  posted_bytes: 1,
  poster_version: null,
}));

audit(
  "viewer",
  () => ({
    "GET /auth/me": { kind: "user", name: "kid", role: "viewer" },
    "GET /nzb-library": ENTRIES,
    "GET /nzb-library/folders": FOLDERS,
    "GET /watch/progress": [
      { library_id: 14, seconds: 60, duration: 120, updated_at: 1, watched: false },
    ],
  }),
  [
    {
      name: "viewer library",
      route: "/",
      expect: (p) => expect(p.getByRole("button", { name: "Kids" })).toBeVisible(),
    },
    { name: "viewer account", route: "/account" },
    { name: "viewer watch", route: "/watch/abc" },
  ],
);
