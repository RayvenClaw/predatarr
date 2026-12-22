/** The Findings filters a person saved under a name (SPEC §9.2.1). */
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, unwrap, type Schemas } from "../api/client";

export type SavedView = Schemas["SavedView"];

export const VIEWS_KEY = ["views"] as const;

export function useSavedViews() {
  return useQuery({
    queryKey: VIEWS_KEY,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/views", { signal })),
    staleTime: 300_000,
  });
}

export function useRefreshViews() {
  const qc = useQueryClient();
  return () => qc.invalidateQueries({ queryKey: VIEWS_KEY });
}

/** Whether the address shows this view; an open item belongs to no filter. */
export function shows(view: SavedView, search: string): boolean {
  const p = new URLSearchParams(search);
  p.delete("item");
  return p.toString() === view.query;
}
