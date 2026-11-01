/**
 * The discovery keys and status, apart from the rest of the discovery queries: the navigation's
 * badge reads the status on every page, and importing it from queries.ts put that whole module
 * (with the infinite-query and mutation code) in the app's first download.
 */
import { useQuery } from "@tanstack/react-query";
import { api, unwrap } from "../../api/client";
import { useLiveStatus } from "../../lib/events";
import type { Catalog } from "./model";

/**
 * Discovery state lives under "discovery", which its events and mutations refetch as a whole.
 * What Sonarr answers (folders and profiles, the rate-limited TVDB lookup) stays outside that
 * family on purpose: a run or an approval does not change it, and refetching it then would hit
 * Sonarr again (and the lookup's one-a-second limit) for nothing.
 */
export const dkeys = {
  all: ["discovery"] as const,
  status: ["discovery", "status"] as const,
  settings: ["discovery", "settings"] as const,
  rules: ["discovery", "rules"] as const,
  candidates: (filter: CandidateFilter) => ["discovery", "candidates", filter] as const,
  candidate: (id: number) => ["discovery", "candidate", id] as const,
  options: (instanceId: number) => ["sonarr-options", instanceId] as const,
  suggestions: (id: number, instanceId: number) => ["tvdb-suggest", id, instanceId] as const,
};

export interface CandidateFilter {
  state?: string;
  q?: string;
  catalog?: Catalog;
  format?: string;
  from?: number;
  to?: number;
}

/**
 * Live updates arrive as `discovery.updated` server-sent events. Polling is only
 * the fallback while the event stream is down: every 5 s during a run, else 30 s.
 */
export function useDiscoveryStatus() {
  // Read while rendering, so a dropped stream starts the polling at once.
  const live = useLiveStatus() === "open";
  return useQuery({
    queryKey: dkeys.status,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/discovery/status", { signal })),
    refetchInterval: (q) => (live ? false : q.state.data?.running ? 5_000 : 30_000),
  });
}
