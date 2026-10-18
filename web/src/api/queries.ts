/** Shared query keys and hooks for data several pages read. */
import { useQuery } from "@tanstack/react-query";
import { api, unwrap, type Schemas } from "./client";

export type Instance = Schemas["InstanceOut"];
export type InstanceStats = Schemas["InstanceStats"];
export type Target = Schemas["TargetOut"];
export type TargetDef = Schemas["TargetDef"];
export type Language = Schemas["LanguageOut"];
export type ItemSummary = Schemas["ItemSummary"];
export type ItemDetail = Schemas["ItemDetail"];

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
};

const anySyncing = (list: Instance[] | undefined) => !!list?.some((i) => i.run.syncing);

/** Poll every 10 s, and every second while a sync runs. */
export function syncAwareInterval(list: Instance[] | undefined) {
  return anySyncing(list) ? 1_000 : 10_000;
}

export function useInstances({ poll = false }: { poll?: boolean } = {}) {
  return useQuery({
    queryKey: keys.instances,
    queryFn: () => unwrap(api.GET("/api/v1/instances")),
    refetchInterval: poll ? (q) => syncAwareInterval(q.state.data) : false,
  });
}

export function useTargets() {
  return useQuery({ queryKey: keys.targets, queryFn: () => unwrap(api.GET("/api/v1/targets")) });
}

export function useLanguages() {
  return useQuery({
    queryKey: keys.languages,
    queryFn: () => unwrap(api.GET("/api/v1/languages")),
    staleTime: Infinity,
  });
}

/** Code → display name, falling back to the code itself. */
export function languageName(langs: Language[] | undefined, code: string): string {
  if (code === "$original") return "Original language";
  return langs?.find((l) => l.code === code)?.name ?? code;
}
