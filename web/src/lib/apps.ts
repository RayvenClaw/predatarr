/** The apps predatarr works with, and what each calls the things in its library. */
import type { Schemas } from "../api/client";

export type AppKind = Schemas["ArrKind"];

export interface App {
  name: string;
  /** In the list of kinds: two of them are called Whisparr. */
  choice: string;
  /** One thing it searches for, and several. */
  item: string;
  items: string;
  /** What holds them (a movie is held by nothing), and several. */
  title: string;
  titles: string;
  /** The categories its indexers file its releases under. */
  categories: string;
}

export const APPS: Record<AppKind, App> = {
  radarr: {
    name: "Radarr",
    choice: "Radarr (movies)",
    item: "movie",
    items: "movies",
    title: "movie",
    titles: "movies",
    categories: "the 2000s",
  },
  sonarr: {
    name: "Sonarr",
    choice: "Sonarr (series)",
    item: "episode",
    items: "episodes",
    title: "series",
    titles: "series",
    categories: "the 5000s",
  },
  lidarr: {
    name: "Lidarr",
    choice: "Lidarr (music)",
    item: "album",
    items: "albums",
    title: "artist",
    titles: "artists",
    categories: "the 3000s",
  },
  readarr: {
    name: "Readarr",
    choice: "Readarr (books)",
    item: "book",
    items: "books",
    title: "author",
    titles: "authors",
    categories: "the 7000s, 3030 (audiobooks) and 8010",
  },
  chaptarr: {
    name: "Chaptarr",
    choice: "Chaptarr (books)",
    item: "book",
    items: "books",
    title: "author",
    titles: "authors",
    categories: "the 7000s, 3030 (audiobooks) and 8010",
  },
  whisparr: {
    name: "Whisparr",
    choice: "Whisparr 2",
    item: "scene",
    items: "scenes",
    title: "site",
    titles: "sites",
    categories: "the 6000s",
  },
  whisparr_v3: {
    name: "Whisparr",
    choice: "Whisparr 3",
    item: "movie",
    items: "movies",
    title: "movie",
    titles: "movies",
    categories: "the 6000s",
  },
};

export const APP_KINDS = Object.keys(APPS) as AppKind[];

/** The app of a kind; a kind this page does not know yet reads as Sonarr's shape. */
export const appOf = (kind: string | null | undefined): App =>
  APPS[(kind ?? "") as AppKind] ?? APPS.sonarr;

export const appName = (kind: string | null | undefined) => appOf(kind).name;

/** Its library is a list of movies. */
export const isMovies = (kind: string) => kind === "radarr" || kind === "whisparr_v3";

/** Music or books: no languages, no seasons, no numbers. */
export const isWorks = (kind: string | null | undefined) =>
  kind === "lidarr" || kind === "readarr" || kind === "chaptarr";

/** Radarr or Sonarr: what works by release names or languages is for these two. */
export const isMain = (kind: string) => kind === "radarr" || kind === "sonarr";

/** Its items come in seasons (Whisparr 2: years) that one search can ask for. */
export const hasSeasons = (kind: string | null | undefined) =>
  kind === "sonarr" || kind === "whisparr";

/** `movies, series and artists`: what these kinds call their titles or items, each word once. */
export function wordsOf(kinds: readonly string[], word: "titles" | "items"): string {
  const present = APP_KINDS.filter((k) => kinds.includes(k));
  const words = [...new Set(present.map((k) => APPS[k][word]))];
  const last = words.pop() ?? "";
  return words.length > 0 ? `${words.join(", ")} and ${last}` : last;
}

export const capital = (text: string) => text.charAt(0).toUpperCase() + text.slice(1);
