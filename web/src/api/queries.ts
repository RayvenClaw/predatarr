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

export const keys = {
  instances: ["instances"] as const,
  instance: (id: number) => ["instances", id] as const,
  stats: ["stats"] as const,
  targets: ["targets"] as const,
  target: (id: number) => ["targets", id] as const,
  languages: ["languages"] as const,
  items: ["items"] as const,
  facets: ["facets"] as const,
  item: (id: number) => ["item", id] as const,
  hunts: ["hunts"] as const,
  queue: ["queue"] as const,
  logs: ["logs"] as const,
  history: ["history"] as const,
  outcomes: ["outcomes"] as const,
};

const anySyncing = (list: Instance[] | undefined) => !!list?.some((i) => i.run.syncing);

/**
 * Without live events: every 10 s, every second while a sync runs. With the SSE stream
 * connected the events drive updates, so polling is only a slow safety net.
 */
export function syncAwareInterval(list: Instance[] | undefined, live = liveConnected()) {
  if (live) return anySyncing(list) ? 5_000 : 60_000;
  return anySyncing(list) ? 1_000 : 10_000;
}

export function useInstances({ poll = false }: { poll?: boolean } = {}) {
  // Read while rendering, so the poll speeds up as soon as the stream drops.
  const live = useLiveStatus() === "open";
  return useQuery({
    queryKey: keys.instances,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/instances", { signal })),
    refetchInterval: poll ? (q) => syncAwareInterval(q.state.data, live) : false,
  });
}

export function useTargets() {
  return useQuery({
    queryKey: keys.targets,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/targets", { signal })),
  });
}

export function useLanguages() {
  return useQuery({
    queryKey: keys.languages,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/languages", { signal })),
    staleTime: Infinity,
  });
}

/** Code → display name, falling back to the code itself. */
export function languageName(langs: Language[] | undefined, code: string): string {
  if (code === "$original") return "Original language";
  return langs?.find((l) => l.code === code)?.name ?? code;
}
