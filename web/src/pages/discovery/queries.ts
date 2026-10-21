/** Server state for the discovery pages. */
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, unwrap, type Schemas } from "../../api/client";
import { useLiveStatus } from "../../lib/events";
import type { RuleDef } from "./model";

export const dkeys = {
  all: ["discovery"] as const,
  status: ["discovery", "status"] as const,
  settings: ["discovery", "settings"] as const,
  rules: ["discovery", "rules"] as const,
  candidates: (filter: CandidateFilter) => ["discovery", "candidates", filter] as const,
  candidate: (id: number) => ["discovery", "candidate", id] as const,
  options: (instanceId: number) => ["discovery", "options", instanceId] as const,
  suggestions: (id: number, instanceId: number) =>
    ["discovery", "suggest", id, instanceId] as const,
};

export interface CandidateFilter {
  state?: string;
  q?: string;
  format?: string;
  from?: number;
  to?: number;
}

const PAGE = 100;

/**
 * Live updates arrive as `discovery.updated` server-sent events. Polling is only
 * the fallback while the event stream is down: every 5 s during a run, else 30 s.
 */
export function useDiscoveryStatus() {
  // Read while rendering, so a dropped stream starts the polling at once.
  const live = useLiveStatus() === "open";
  return useQuery({
    queryKey: dkeys.status,
    queryFn: () => unwrap(api.GET("/api/v1/discovery/status")),
    refetchInterval: (q) => (live ? false : q.state.data?.running ? 5_000 : 30_000),
  });
}

export function useCandidates(filter: CandidateFilter) {
  return useInfiniteQuery({
    queryKey: dkeys.candidates(filter),
    queryFn: ({ pageParam }) =>
      unwrap(
        api.GET("/api/v1/discovery/candidates", {
          params: {
            query: {
              ...(filter.state ? { state: filter.state } : {}),
              ...(filter.q ? { q: filter.q } : {}),
              ...(filter.format ? { format: filter.format } : {}),
              ...(filter.from !== undefined ? { from: filter.from } : {}),
              ...(filter.to !== undefined ? { to: filter.to } : {}),
              ...(pageParam ? { cursor: pageParam } : {}),
              limit: PAGE,
            },
          },
        }),
      ),
    initialPageParam: "",
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
}

export function useCandidate(id: number | null) {
  return useQuery({
    queryKey: dkeys.candidate(id ?? 0),
    queryFn: () =>
      unwrap(api.GET("/api/v1/discovery/candidates/{id}", { params: { path: { id: id ?? 0 } } })),
    enabled: id !== null,
  });
}

export function useRules() {
  return useQuery({
    queryKey: dkeys.rules,
    queryFn: () => unwrap(api.GET("/api/v1/discovery/rules")),
  });
}

export function useDiscoverySettings() {
  return useQuery({
    queryKey: dkeys.settings,
    queryFn: () => unwrap(api.GET("/api/v1/discovery/settings")),
  });
}

export function useSonarrOptions(instanceId: number) {
  return useQuery({
    queryKey: dkeys.options(instanceId),
    queryFn: () =>
      unwrap(
        api.GET("/api/v1/discovery/sonarr/{id}/options", { params: { path: { id: instanceId } } }),
      ),
    enabled: instanceId > 0,
    staleTime: 60_000,
  });
}

export function useSuggestions(id: number, instanceId: number, enabled: boolean) {
  return useQuery({
    queryKey: dkeys.suggestions(id, instanceId),
    queryFn: () =>
      unwrap(
        api.GET("/api/v1/discovery/candidates/{id}/tvdb-suggestions", {
          params: { path: { id }, query: { instance_id: instanceId } },
        }),
      ),
    enabled: enabled && instanceId > 0,
    staleTime: Infinity,
  });
}

type ActionBody = Schemas["DiscoveryActions"];

/** The server takes at most this many ids per action call. */
const MAX_ACTION_IDS = 200;

/**
 * approve / reject / reset / map, in calls of at most 200 ids so a larger selection is not cut
 * short; everything discovery-related is refetched after.
 */
export function useDiscoveryAction() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: async (body: ActionBody) => {
      const out: Schemas["DiscoveryActionResult"] = { affected: [], skipped: [] };
      for (let i = 0; i < body.ids.length; i += MAX_ACTION_IDS) {
        const part = await unwrap(
          api.POST("/api/v1/discovery/actions", {
            body: { ...body, ids: body.ids.slice(i, i + MAX_ACTION_IDS) },
          }),
        );
        out.affected.push(...part.affected);
        out.skipped.push(...part.skipped);
      }
      return out;
    },
    onSettled: () => qc.invalidateQueries({ queryKey: dkeys.all }),
  });
}

export function useRunNow() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => unwrap(api.POST("/api/v1/discovery/run")),
    onSettled: () => qc.invalidateQueries({ queryKey: dkeys.status }),
  });
}

export function useSaveRule() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({
      id,
      position,
      definition,
    }: {
      id?: number;
      position: number;
      definition: RuleDef;
    }) =>
      id === undefined
        ? unwrap(api.POST("/api/v1/discovery/rules", { body: { position, definition } }))
        : unwrap(
            api.PUT("/api/v1/discovery/rules/{id}", {
              params: { path: { id } },
              body: { position, definition },
            }),
          ),
    onSettled: () => qc.invalidateQueries({ queryKey: dkeys.all }),
  });
}

export function useDeleteRule() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (id: number) =>
      unwrap(api.DELETE("/api/v1/discovery/rules/{id}", { params: { path: { id } } })),
    onSettled: () => qc.invalidateQueries({ queryKey: dkeys.all }),
  });
}

export function usePreviewRule() {
  return useMutation({
    mutationFn: (definition: RuleDef) =>
      unwrap(api.POST("/api/v1/discovery/rules/preview", { body: { definition } })),
  });
}

export function usePatchSettings() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (patch: Partial<Schemas["DiscoverySettings"]>) =>
      // The server takes a partial object; its OpenAPI body is a free-form object.
      unwrap(api.PATCH("/api/v1/discovery/settings", { body: patch as Record<string, never> })),
    onSuccess: (data) => qc.setQueryData(dkeys.settings, data),
    onSettled: () => qc.invalidateQueries({ queryKey: dkeys.status }),
  });
}
