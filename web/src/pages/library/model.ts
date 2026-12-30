/** The Library page's filters as they live in the address, and small view helpers. */
import type { Schemas } from "../../api/client";

export type LibraryEntry = Schemas["LibraryEntry"];
export type LibraryDetail = Schemas["LibraryDetail"];
export type LibraryEpisode = Schemas["LibraryEpisode"];
export type LibraryFile = Schemas["FileDetail"];
export type LibraryFacets = Schemas["LibraryFacets"];

export const SORTS = [
  ["title", "Title A–Z"],
  ["-title", "Title Z–A"],
  ["-added", "Recently added"],
  ["-released", "Newest release"],
  ["released", "Oldest release"],
  ["-rating", "Best rated"],
  ["-size", "Largest on disk"],
  ["-year", "Year, newest"],
] as const;

export const FILES = [
  ["", "Any files"],
  ["complete", "All files on disk"],
  ["missing", "Missing files"],
  ["none", "No files"],
] as const;

export const STATUS_LABEL: Record<string, string> = {
  tba: "TBA",
  announced: "Announced",
  inCinemas: "In cinemas",
  released: "Released",
  deleted: "Removed from the metadata source",
  continuing: "Continuing",
  ended: "Ended",
  upcoming: "Upcoming",
};

export const statusLabel = (s: string | null | undefined) => (s ? (STATUS_LABEL[s] ?? s) : "");

/** The filters the page understands, read from the address (unknown values are dropped). */
export interface Filters {
  q: string;
  media: "" | "movie" | "series";
  instance: number | null;
  /** A quality profile id of `instance`; dropped without one. */
  profile: number | null;
  files: "" | "complete" | "missing" | "none";
  status: string;
  genre: string;
  monitored: "" | "true" | "false";
  sort: string;
}

const pick = <T extends string>(v: string | null, allowed: readonly T[], fallback: T): T =>
  allowed.includes(v as T) ? (v as T) : fallback;

export function readFilters(p: URLSearchParams): Filters {
  const instance = Number(p.get("instance"));
  const profile = Number(p.get("profile"));
  const inst = Number.isSafeInteger(instance) && instance > 0 ? instance : null;
  return {
    // A pasted address may hold what the server refuses (a control character in q, a comma in
    // genre): dropped here, or every grid request would fail.
    q: (p.get("q") ?? "").replace(/\p{Cc}/gu, "").slice(0, 200),
    media: pick(p.get("media"), ["", "movie", "series"] as const, ""),
    instance: inst,
    profile: inst && Number.isSafeInteger(profile) && profile > 0 ? profile : null,
    files: pick(p.get("files"), ["", "complete", "missing", "none"] as const, ""),
    status: pick(p.get("status"), ["", ...Object.keys(STATUS_LABEL)], ""),
    genre: (p.get("genre") ?? "").replace(/[\p{Cc},]/gu, "").slice(0, 64),
    monitored: pick(p.get("monitored"), ["", "true", "false"] as const, ""),
    sort: pick(
      p.get("sort"),
      SORTS.map(([k]) => k),
      "title",
    ),
  };
}

/** The API query for the filters: empty ones left out. */
export function apiQuery(f: Filters) {
  return {
    q: f.q || undefined,
    media: f.media || undefined,
    instance: f.instance ?? undefined,
    profile: f.profile ?? undefined,
    files: f.files || undefined,
    status: f.status || undefined,
    genre: f.genre || undefined,
    monitored: f.monitored === "" ? undefined : f.monitored === "true",
    sort: f.sort === "title" ? undefined : f.sort,
  };
}

/** How many of the filter selects are set (the search text is not one of them). */
export const activeFilters = (f: Filters) =>
  [f.media, f.instance, f.profile, f.files, f.status, f.genre, f.monitored].filter(Boolean).length;

export const anyFilter = (f: Filters) =>
  !!(f.q || f.media || f.instance || f.profile || f.files || f.status || f.genre || f.monitored);

/** Relative to <base href>; the version makes the browser keep the image until it changes. */
export function imageUrl(id: number, cover: string, version: string | undefined) {
  return `api/v1/library/${id}/images/${cover}${version ? `?v=${encodeURIComponent(version)}` : ""}`;
}

/** How complete a title is on disk: the grid's bar colour and its words. */
export function progress(e: Pick<LibraryEntry, "file_count" | "wanted_count" | "monitored">) {
  const { file_count: have, wanted_count: want } = e;
  if (want === 0)
    return {
      tone: "none" as const,
      share: have > 0 ? 1 : 0,
      text: have > 0 ? `${have} on disk` : "Nothing wanted yet",
    };
  const share = Math.min(1, have / want);
  const tone =
    have >= want ? ("ok" as const) : have === 0 ? ("danger" as const) : ("warn" as const);
  const tail = e.monitored ? "" : ", unmonitored";
  return { tone, share, text: `${have} of ${want} on disk${tail}` };
}

/** `5.1`, `2.0`; the *arr reports 6 channels as 5.1 already. */
export function channels(c: number | null | undefined) {
  return c ? c.toFixed(1) : null;
}

/** Links out to the title's pages on the metadata sites. */
export function externalLinks(d: LibraryDetail) {
  const out: [string, string][] = [];
  if (d.imdb_id) out.push(["IMDb", `https://www.imdb.com/title/${encodeURIComponent(d.imdb_id)}/`]);
  if (d.tmdb_id) {
    const kind = d.media === "movie" ? "movie" : "tv";
    out.push(["TMDb", `https://www.themoviedb.org/${kind}/${d.tmdb_id}`]);
  }
  if (d.tvdb_id) out.push(["TheTVDB", `https://thetvdb.com/?tab=series&id=${d.tvdb_id}`]);
  if (d.youtube_trailer_id)
    out.push([
      "Trailer",
      `https://www.youtube.com/watch?v=${encodeURIComponent(d.youtube_trailer_id)}`,
    ]);
  return out;
}

/** Episodes grouped by season, in the order the API sends them (newest season first). */
export function bySeason(episodes: LibraryEpisode[]) {
  const map = new Map<number, LibraryEpisode[]>();
  for (const e of episodes) {
    const list = map.get(e.season);
    if (list) list.push(e);
    else map.set(e.season, [e]);
  }
  return [...map.entries()];
}

export const RATING_LABEL: Record<string, string> = {
  imdb: "IMDb",
  tmdb: "TMDb",
  metacritic: "Metacritic",
  rottenTomatoes: "Rotten Tomatoes",
  trakt: "Trakt",
  sonarr: "Rating",
  lidarr: "MusicBrainz",
  readarr: "Goodreads",
  chaptarr: "Rating",
};

export function ratingText(r: { source: string; value: number }) {
  const scale100 = r.source === "metacritic" || r.source === "rottenTomatoes";
  return scale100
    ? `${Math.round(r.value)}${r.source === "rottenTomatoes" ? "%" : ""}`
    : r.value.toFixed(1);
}

/** "2 h 1 min" for 121 minutes. */
export function runtimeText(minutes: number | null | undefined) {
  if (!minutes) return null;
  const h = Math.floor(minutes / 60);
  const m = minutes % 60;
  return h ? `${h} h${m ? ` ${m} min` : ""}` : `${m} min`;
}
