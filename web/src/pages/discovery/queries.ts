/** Server state for the discovery pages. */
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, api, unwrap, type Schemas } from "../../api/client";
import { plural } from "../../lib/format";
import type { DestKind, RuleDef } from "./model";

export { dkeys, useDiscoveryStatus, type CandidateFilter } from "./status";
import { dkeys, type CandidateFilter } from "./status";

const PAGE = 100;

export function useCandidates(filter: CandidateFilter) {
  return useInfiniteQuery({
    queryKey: dkeys.candidates(filter),
    queryFn: ({ pageParam, signal }) =>
      unwrap(
        api.GET("/api/v1/discovery/candidates", {
          params: {
            query: {
              ...(filter.state ? { state: filter.state } : {}),
              ...(filter.q ? { q: filter.q } : {}),
              ...(filter.catalog ? { catalog: filter.catalog } : {}),
              ...(filter.format ? { format: filter.format } : {}),
              ...(filter.from !== undefined ? { from: filter.from } : {}),
              ...(filter.to !== undefined ? { to: filter.to } : {}),
              ...(pageParam ? { cursor: pageParam } : {}),
              limit: PAGE,
            },
          },
          signal,
        }),
      ),
    initialPageParam: "",
    getNextPageParam: (last) => last.next_cursor ?? undefined,
    // A new search or filter keeps the list in place until its answer is in. Another view does
    // not: its tab would show the last view's rows, ready to be ticked.
    placeholderData: (prev, prevQuery) =>
      prevQuery?.queryKey[2].state === filter.state ? prev : undefined,
  });
}

export function useCandidate(id: number | null) {
  return useQuery({
    queryKey: dkeys.candidate(id ?? 0),
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/discovery/candidates/{id}", {
          params: { path: { id: id ?? 0 } },
          signal,
        }),
      ),
    enabled: id !== null,
  });
}

export function useRules() {
  return useQuery({
    queryKey: dkeys.rules,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/discovery/rules", { signal })),
  });
}

export function useDiscoverySettings() {
  return useQuery({
    queryKey: dkeys.settings,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/discovery/settings", { signal })),
  });
}

export function useSonarrOptions(instanceId: number) {
  return useArrOptions("sonarr", instanceId);
}

/** Root folders, quality profiles and tags of the Sonarr or Radarr a rule points at. */
export function useArrOptions(kind: DestKind, instanceId: number) {
  return useQuery({
    // Instance ids are unique across kinds, so the id alone keys the answer.
    queryKey: dkeys.options(instanceId),
    queryFn: ({ signal }) =>
      unwrap(
        kind === "radarr"
          ? api.GET("/api/v1/discovery/radarr/{id}/options", {
              params: { path: { id: instanceId } },
              signal,
            })
          : api.GET("/api/v1/discovery/sonarr/{id}/options", {
              params: { path: { id: instanceId } },
              signal,
            }),
      ),
    enabled: instanceId > 0,
    staleTime: 60_000,
  });
}

export function useSuggestions(id: number, instanceId: number, enabled: boolean) {
  return useQuery({
    queryKey: dkeys.suggestions(id, instanceId),
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/discovery/candidates/{id}/tvdb-suggestions", {
          params: { path: { id }, query: { instance_id: instanceId } },
          signal,
        }),
      ),
    enabled: enabled && instanceId > 0,
    staleTime: Infinity,
  });
}

/** TMDB films Radarr's lookup finds by a movie's title. */
export function useMovieSuggestions(id: number, instanceId: number, enabled: boolean) {
  return useQuery({
    queryKey: [...dkeys.suggestions(id, instanceId), "tmdb"],
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/discovery/candidates/{id}/tmdb-suggestions", {
          params: { path: { id }, query: { instance_id: instanceId } },
          signal,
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
 * short; the discovery family is refetched after. A call failing after earlier ones went through
 * says how many shows those changed, since they stay changed.
 */
export function useDiscoveryAction() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: async (body: ActionBody) => {
      const out: Schemas["DiscoveryActionResult"] = { affected: [], skipped: [] };
      for (let i = 0; i < body.ids.length; i += MAX_ACTION_IDS) {
        let part: Schemas["DiscoveryActionResult"];
        try {
          part = await unwrap(
            api.POST("/api/v1/discovery/actions", {
              body: { ...body, ids: body.ids.slice(i, i + MAX_ACTION_IDS) },
            }),
          );
        } catch (e) {
          if (i === 0 || !(e instanceof ApiError)) throw e;
          const done = `${plural(out.affected.length, "show")} changed before this failed.`;
          throw new ApiError(e.status, e.code, `${e.message} ${done}`, e.requestId);
        }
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
    mutationFn: (backups: boolean) =>
      unwrap(api.POST("/api/v1/discovery/run", { params: { query: { backups } } })),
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
