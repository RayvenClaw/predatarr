/** Data hooks and wording for the language titles page (docs/specs/language-titles.md §8.1). */
import { keepPreviousData, useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { api, unwrap, type Schemas } from "../../api/client";

export type TitleItem = Schemas["TitleItem"];
export type TitleDetail = Schemas["TitleDetail"];
export type TitleList = Schemas["TitleList"];
export type TitleSources = Schemas["SourcesOut"];
export type MatchResult = Schemas["MatchOut"];
export type RenameRow = Schemas["RenameOut"];
export type TitleStat = Schemas["StatDay"];

export const titleKeys = {
  all: ["titles"] as const,
  lists: ["titles", "list"] as const,
  list: (f: ListFilter) => ["titles", "list", f] as const,
  details: ["titles", "detail"] as const,
  detail: (id: number) => ["titles", "detail", id] as const,
  sources: ["titles", "sources"] as const,
  renames: ["titles", "renames"] as const,
  stats: (days: number) => ["titles", "stats", days] as const,
};

export interface ListFilter {
  instance: string;
  status: string;
  text: string;
}

/** Items per page; the server takes at most 200 per request. */
export const PAGE = 50;

/** The library titles, a page at a time: each page starts after the items already loaded. */
export function useTitles(f: ListFilter) {
  return useInfiniteQuery({
    queryKey: titleKeys.list(f),
    queryFn: ({ pageParam, signal }) =>
      unwrap(
        api.GET("/api/v1/titles", {
          params: {
            query: {
              ...(f.instance ? { instance_id: Number(f.instance) } : {}),
              ...(f.status ? { status: f.status } : {}),
              ...(f.text.trim() ? { q: f.text.trim() } : {}),
              limit: PAGE,
              ...(pageParam ? { offset: pageParam } : {}),
            },
          },
          signal,
        }),
      ),
    initialPageParam: 0,
    getNextPageParam: (last, pages) => {
      const loaded = pages.reduce((n, p) => n + p.items.length, 0);
      return last.items.length > 0 && loaded < last.total ? loaded : undefined;
    },
    placeholderData: keepPreviousData,
  });
}

export function useTitle(id: number) {
  return useQuery({
    queryKey: titleKeys.detail(id),
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/titles/{id}", { params: { path: { id } }, signal })),
  });
}

export function useTitleSources() {
  return useQuery({
    queryKey: titleKeys.sources,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/titles/sources", { signal })),
    refetchInterval: (q) => (q.state.data?.sources.some((s) => s.running) ? 2_000 : false),
  });
}

/** What language titles did per day and instance over the last days. */
export function useTitleStats(days: number) {
  return useQuery({
    queryKey: titleKeys.stats(days),
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/titles/stats", { params: { query: { days } }, signal })),
    placeholderData: keepPreviousData,
  });
}

export function useRenames() {
  return useQuery({
    queryKey: titleKeys.renames,
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/titles/renames", { params: { query: {} }, signal })),
  });
}

export const SOURCE_NAME: Record<string, string> = {
  imdb: "IMDb dataset",
  wikidata: "Wikidata",
};

export const SOURCE_ERROR: Record<string, string> = {
  unreachable: "The host could not be reached.",
  too_large: "The download was larger than expected, so it was not used.",
  unreadable: "The download could not be read.",
  timeout: "The download took too long.",
  internal: "Something went wrong on this side.",
  http_429: "The service asked for fewer requests.",
};

export function sourceError(code: string): string {
  return (
    SOURCE_ERROR[code] ?? (code.startsWith("http_") ? `The host answered ${code.slice(5)}.` : code)
  );
}

export const ALIAS_SOURCE: Record<string, string> = {
  arr: "From the *arr",
  imdb: "IMDb",
  wikidata: "Wikidata",
  manual: "Yours",
};

export const MATCH_TEXT: Record<string, string> = {
  none: "No library title starts like this release. It would be left alone.",
  own: "Already carries the title the *arr expects. Nothing to change.",
  rename: "Would be renamed.",
  skipped: "Matched, but left alone.",
};

export const SKIP_REASON: Record<string, string> = {
  ambiguous: "two library titles share this name and the year does not decide",
  other_item: "it belongs to another library title than the one searched",
  year_mismatch: "the year is not this title's year",
  year_missing: "the release lacks the year that tells this title from a namesake",
  season_title: "the name is a later season's, and the release does not say which season it is",
};

export type TitleYield = Schemas["TitleYield"];
export type TitleYieldSettings = Schemas["TitleYieldSettings"];

/** Where an extra search's title came from, as the yield table names it. */
export const YIELD_SOURCE: Record<string, string> = {
  library: "The *arr's own title",
  arr: "The *arr's alternate titles",
  imdb: "IMDb dataset",
  wikidata: "Wikidata",
  manual: "Your own aliases",
};

/** What the extra searches brought over the last days (language-titles spec §7.3). */
export function useTitleYield(days: number) {
  return useQuery({
    queryKey: ["titles", "yield", days] as const,
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/titles/yield", { params: { query: { days } }, signal })),
    placeholderData: keepPreviousData,
  });
}
