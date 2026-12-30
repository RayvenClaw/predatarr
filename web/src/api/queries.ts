/** Shared query keys and hooks for data several pages read. */
import { useQuery } from "@tanstack/react-query";
import { liveConnected, useLiveStatus } from "../lib/events";
import { api, unwrap, type Schemas } from "./client";

export type Instance = Schemas["InstanceOut"];
export type InstanceStats = Schemas["InstanceStats"];
export type Target = Schemas["TargetOut"];
export type TargetDef = Schemas["TargetDef"];
export type Language = Schemas["LanguageOut"];
export type ItemSummary = Schemas["ItemSummary"];
export type ItemDetail = Schemas["ItemDetail"];
export type Hunt = Schemas["HuntOut"];
export type HuntStatus = Schemas["HuntStatus"];
export type LogEntry = Schemas["LogEntry"];
export type QueueAction = Schemas["ActionOut"];
export type QueueEntry = Schemas["EntryOut"];
export type HistoryDay = Schemas["HistoryDay"];
export type Outcomes = Schemas["OutcomesOut"];
export type Forecast = Schemas["ForecastOut"];
export type InstanceForecast = Schemas["InstanceForecast"];
export type ForecastEstimate = Schemas["ForecastEstimate"];
export type ForecastScenario = Schemas["ForecastScenario"];

export const keys = {
  instances: ["instances"] as const,
  instance: (id: number) => ["instances", id] as const,
  stats: ["stats"] as const,
  targets: ["targets"] as const,
  target: (id: number) => ["targets", id] as const,
  languages: ["languages"] as const,
  titleLanguages: ["titles", "languages"] as const,
  items: ["items"] as const,
  facets: ["facets"] as const,
  item: (id: number) => ["item", id] as const,
  hunts: ["hunts"] as const,
  seriesIgnores: ["series-ignores"] as const,
  groupBlocks: (instanceId: number) => ["group-blocks", instanceId] as const,
  queue: ["queue"] as const,
  logs: ["logs"] as const,
  history: ["history"] as const,
  outcomes: ["outcomes"] as const,
  forecast: ["forecast"] as const,
  problems: ["system", "problems"] as const,
  preflight: (id: number) => ["preflight", id] as const,
  assignments: (id: number) => ["assignments", id] as const,
  indexerSync: (id: number) => ["indexer-sync", id] as const,
};

const anySyncing = (list: Instance[] | undefined) => !!list?.some((i) => i.run.syncing);

/**
 * Without live events: every 10 s, every second while a sync runs. With the SSE stream
 * connected the events drive updates (sync.progress patches the cached list every second), so
 * polling is only a slow safety net.
 */
export function syncAwareInterval(list: Instance[] | undefined, live = liveConnected()) {
  if (live) return 60_000;
  return anySyncing(list) ? 1_000 : 10_000;
}

export function useInstances({ poll = false }: { poll?: boolean } = {}) {
  // Read while rendering, so the poll speeds up as soon as the stream drops.
  const live = useLiveStatus() === "open";
  return useQuery({
    queryKey: keys.instances,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/instances", { signal })),
    // Most pages use it, and events keep it current: a navigation need not ask again.
    staleTime: 30_000,
    refetchInterval: poll ? (q) => syncAwareInterval(q.state.data, live) : false,
  });
}

/** Which app the instance is; `undefined` until the instances are known. */
export function useAppKind(instance: number): Schemas["ArrKind"] | undefined {
  return useInstances().data?.find((i) => i.id === instance)?.kind;
}

export function useTargets() {
  return useQuery({
    queryKey: keys.targets,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/targets", { signal })),
  });
}

/** The quality names of the items' files, most common first; asked only while `enabled`. */
export function useItemQualities(instance: number | null, enabled: boolean) {
  return useQuery({
    queryKey: ["item-qualities", instance],
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/items/qualities", {
          params: { query: instance === null ? {} : { instance } },
          signal,
        }),
      ),
    enabled,
    staleTime: 60_000,
  });
}

export function useLanguages() {
  return useQuery({
    queryKey: keys.languages,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/languages", { signal })),
    staleTime: Infinity,
  });
}

/** The languages an instance can keep titles in (setting `titles_languages`). */
export function useTitleLanguages() {
  return useQuery({
    queryKey: keys.titleLanguages,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/titles/languages", { signal })),
    staleTime: Infinity,
  });
}

/** Code → display name, falling back to the code itself. */
export function languageName(langs: Language[] | undefined, code: string): string {
  if (code === "$original") return "Original language";
  return langs?.find((l) => l.code === code)?.name ?? code;
}

/** What `loadMore` needs of an infinite query's result. */
export interface MorePages {
  data?: { pages: readonly unknown[] };
  fetchNextPage: (options: { cancelRefetch: boolean }) => Promise<{
    data?: { pages: readonly unknown[] };
    hasNextPage: boolean;
    isFetchNextPageError: boolean;
  }>;
}

/**
 * "Load more" for an infinite list. A refresh in flight (a live event's, a poll's) is waited for,
 * not cancelled: cancelled, it would be lost, as the next page builds on the old pages and its
 * answer clears the list's stale mark. The page asked for follows once the refresh is in.
 */
export async function loadMore(list: MorePages): Promise<void> {
  const had = list.data?.pages.length ?? 0;
  const r = await list.fetchNextPage({ cancelRefetch: false });
  // That joined a refresh, which keeps the number of pages: now the next one.
  if ((r.data?.pages.length ?? 0) <= had && r.hasNextPage && !r.isFetchNextPageError) {
    await list.fetchNextPage({ cancelRefetch: false });
  }
}
