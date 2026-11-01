/** The Library page's queries. Every key starts with "library", the family live events refresh. */
import { keepPreviousData, useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { api, unwrap } from "../../api/client";
import { apiQuery, type Filters } from "./model";

/** Titles per page: about ten rows of the grid on a wide screen. */
export const PAGE = 120;

export const libraryKeys = {
  all: ["library"] as const,
  list: (f: Filters) => ["library", "list", apiQuery(f)] as const,
  facets: ["library", "facets"] as const,
  matches: (q: string) => ["library", "matches", q] as const,
  // A family of its own: item events refresh it, not the grid.
  title: (id: number) => ["library-title", id] as const,
  dubs: (id: number) => ["library-title", id, "dubs"] as const,
};

export function useLibrary(f: Filters) {
  return useInfiniteQuery({
    queryKey: libraryKeys.list(f),
    queryFn: ({ pageParam, signal }) =>
      unwrap(
        api.GET("/api/v1/library", {
          params: { query: { ...apiQuery(f), offset: pageParam, limit: PAGE } },
          signal,
        }),
      ),
    initialPageParam: 0,
    getNextPageParam: (last) => {
      const next = last.offset + last.items.length;
      return last.items.length > 0 && next < last.total ? next : undefined;
    },
    // A new filter keeps the old grid up until its first page is there.
    placeholderData: keepPreviousData,
    // library.updated marks it stale when the titles change: Back from a title asks for nothing.
    staleTime: 5 * 60_000,
  });
}

/** The titles that best match a search of at least two characters, for a short list of hits. */
export function useLibraryMatches(q: string, limit: number) {
  return useQuery({
    queryKey: libraryKeys.matches(q),
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/library", { params: { query: { q, sort: "match", limit } }, signal }),
      ),
    enabled: q.length >= 2,
    // The last hits stay up while the next ones load, so the list does not jump per keystroke.
    placeholderData: keepPreviousData,
    staleTime: 60_000,
  });
}

export function useLibraryFacets() {
  return useQuery({
    queryKey: libraryKeys.facets,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/library/facets", { signal })),
    staleTime: 60_000,
  });
}

export function useLibraryTitle(id: number) {
  return useQuery({
    queryKey: libraryKeys.title(id),
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/library/{id}", { params: { path: { id } }, signal })),
    enabled: id > 0,
  });
}

export function refreshTitle(id: number) {
  return unwrap(api.POST("/api/v1/library/{id}/refresh", { params: { path: { id } } }));
}
