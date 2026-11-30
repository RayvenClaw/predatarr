/** Server state for the Add title page. */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, unwrap, type Schemas } from "../../api/client";
import { libraryKeys } from "../library/queries";

export type LookupTitle = Schemas["LookupTitle"];
export type LookupInstance = Schemas["LookupInstance"];
export type LookupAddIn = Schemas["LookupAddIn"];
export type LookupKind = "all" | "movie" | "series";

export const TERM_MIN = 2;
export const TERM_MAX = 200;

export const lookupKey = (term: string, kind: LookupKind) => ["lookup", term, kind] as const;

/** Titles Radarr and Sonarr know by that name, with their posters. Run by pressing Search. */
export function useLookup(term: string, kind: LookupKind) {
  return useQuery({
    queryKey: lookupKey(term, kind),
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/lookup", {
          params: { query: { term, ...(kind === "all" ? {} : { kind }) } },
          signal,
        }),
      ),
    enabled: term.length >= TERM_MIN,
    // The metadata hardly changes, but what is in a library does: look again after a minute.
    staleTime: 60_000,
    retry: false,
  });
}

/** The poster, served by predatarr from the fixed image hosts. Relative to <base href>. */
export const posterUrl = (poster: string) => `api/v1/lookup/cover?u=${encodeURIComponent(poster)}`;

export function useAddTitle() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: LookupAddIn) => unwrap(api.POST("/api/v1/lookup/add", { body })),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["lookup"] });
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
    },
  });
}

export function useSearchTitle() {
  return useMutation({
    mutationFn: (body: Schemas["LookupSearchIn"]) =>
      unwrap(api.POST("/api/v1/lookup/search", { body })),
  });
}

/** The manual search for a title: its id narrows the indexers' answers to that very title. */
export function releasesLink(t: LookupTitle): string {
  const id =
    t.kind === "movie"
      ? t.tmdb_id
        ? `{TmdbId:${t.tmdb_id}}`
        : ""
      : t.tvdb_id
        ? `{TvdbId:${t.tvdb_id}}`
        : "";
  const params = new URLSearchParams({
    q: `${t.title} ${id}`.trim().slice(0, 200),
    kind: t.kind === "movie" ? "movie" : "tv",
  });
  return `/indexers/search?${params.toString()}`;
}
