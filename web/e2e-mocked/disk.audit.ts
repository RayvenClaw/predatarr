import { expect } from "@playwright/test";
import { audit } from "./scene";

// Storage and film series: long names, many qualities, wide numbers, missing posters.
const GB = 1024 ** 3;
const group = (id: number | null, name: string, gb: number) => ({
  id,
  name,
  files: Math.round(gb / 3),
  bytes: gb * GB,
  bytes_per_hour: 6.4 * GB,
});
const STORAGE = {
  files: 56_214,
  bytes: 91_300 * GB,
  bytes_per_hour: 3.1 * GB,
  total: 4120,
  instances: [group(1, "Radarr", 52_000), group(2, "Sonarr", 39_300)],
  qualities: [
    "Bluray-2160p Remux",
    "Bluray-1080p",
    "WEBDL-2160p",
    "WEBDL-1080p",
    "WEBRip-1080p",
    "HDTV-1080p",
    "HDTV-720p",
    "Bluray-576p",
    "DVD",
    "Unknown",
  ].map((name, i) => group(null, name, 30_000 / (i + 1) ** 1.6)),
  targets: [group(3, "German or original with subtitles", 70_000), group(0, "No target", 21_300)],
  titles: Array.from({ length: 6 }, (_, i) => ({
    id: i + 1,
    instance_id: 1,
    instance_name: i % 2 ? "Sonarr" : "Radarr",
    media: i % 2 ? "series" : "movie",
    title: i === 1 ? "A series with a fairly long name that has to wrap somewhere" : `Film ${i}`,
    year: 2001,
    qualities: i % 2 ? ["WEBDL-1080p", "HDTV-720p"] : ["Bluray-1080p"],
    files: i % 2 ? 212 : 1,
    bytes: (900 - i * 140) * GB,
    bytes_per_hour: 30 * GB,
    times_usual: i === 0 ? 5 : i === 2 ? null : 1.1,
    extra_bytes: 48 * GB,
  })),
  next_offset: 50,
};

const film = (n: number, title: string, owned: boolean, over = {}) => ({
  film: {
    kind: "movie",
    title,
    year: 1999 + n,
    overview: null,
    tmdb_id: 600 + n,
    tvdb_id: null,
    imdb_id: null,
    runtime: 136,
    status: "released",
    studio: null,
    genres: [],
    seasons: null,
    rating: null,
    poster: null,
    instances: [
      { instance_id: 1, name: "Radarr", arr_id: owned ? n : null, library_id: owned ? n : null },
    ],
  },
  out: true,
  owned,
  has_file: owned,
  ...over,
});
const preset = {
  instance_id: 1,
  root_folder: "/movies",
  quality_profile_id: 4,
  minimum_availability: "released",
  tags: ["german"],
  monitored: true,
};
const SERIES = {
  total: 212,
  missing: 480,
  asked: 1,
  problems: [],
  next_offset: 30,
  collections: [
    {
      tmdb_id: 1,
      title: "The Matrix Collection",
      owned: 2,
      missing: 2,
      parts: [
        film(1, "The Matrix", true),
        film(2, "The Matrix Reloaded", false),
        film(3, "The Matrix Revolutions", true, { has_file: false }),
        film(4, "A film with a much longer name than all of the others", false, { out: false }),
      ],
      presets: [preset],
    },
    {
      tmdb_id: 2,
      title: "A pair",
      owned: 1,
      missing: 1,
      parts: [film(11, "One", true), film(12, "Two", false)],
      presets: [{ ...preset, monitored: false }],
    },
  ],
};
const OPTIONS = {
  root_folders: ["/movies"],
  quality_profiles: [{ id: 4, name: "HD-1080p" }],
  tags: [],
};

audit(
  "disk",
  () => ({
    "GET /library/storage": STORAGE,
    "GET /collections": SERIES,
    "GET /discovery/radarr/{id}/options": OPTIONS,
  }),
  [
    {
      name: "storage",
      route: "/storage",
      expect: (p) => expect(p.getByText("5× usual")).toBeVisible(),
    },
    { name: "storage filtered", route: "/storage?quality=DVD&target=0&sort=extra" },
    {
      name: "film series",
      route: "/film-series",
      expect: (p) => expect(p.getByRole("region", { name: "The Matrix Collection" })).toBeVisible(),
      dialog: { open: (p) => p.getByRole("button", { name: /Add The Matrix Reloaded/ }).click() },
    },
  ],
);
