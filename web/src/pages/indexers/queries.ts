/** Data hooks and wording for the indexer pages (docs/specs/indexer-proxy.md §10.1). */
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { api, unwrap, type Schemas } from "../../api/client";

export type Indexer = Schemas["IndexerOut"];
export type IndexerLink = Schemas["LinkOut"];
export type SyncSettings = Schemas["SyncSettingsOut"];
export type SyncPreview = Schemas["SyncPreview"];
export type SyncResult = Schemas["SyncResultOut"];
export type CacheStats = Schemas["CacheOut"];
export type ProxyKeyStatus = Schemas["ProxyKeyStatus"];
export type IndexerStats = Schemas["IndexerStatsOut"];
export type StatsDay = Schemas["StatsDayOut"];

export const indexerKeys = {
  all: ["indexers"] as const,
  sync: (instanceId: number) => ["indexer-sync", instanceId] as const,
  proxyKey: (instanceId: number) => ["proxy-key", instanceId] as const,
  cache: ["indexer-cache"] as const,
  stats: (days: number) => ["indexer-stats", days] as const,
};

export function useIndexers() {
  return useQuery({
    queryKey: indexerKeys.all,
    queryFn: () => unwrap(api.GET("/api/v1/indexers")),
  });
}

export function useSyncSettings(instanceId: number) {
  return useQuery({
    queryKey: indexerKeys.sync(instanceId),
    queryFn: () =>
      unwrap(
        api.GET("/api/v1/instances/{id}/indexer-sync", { params: { path: { id: instanceId } } }),
      ),
  });
}

export function useProxyKeyStatus(instanceId: number) {
  return useQuery({
    queryKey: indexerKeys.proxyKey(instanceId),
    queryFn: () =>
      unwrap(api.GET("/api/v1/instances/{id}/proxy-key", { params: { path: { id: instanceId } } })),
  });
}

export function useCacheStats() {
  return useQuery({
    queryKey: indexerKeys.cache,
    queryFn: () => unwrap(api.GET("/api/v1/cache")),
  });
}

/** Every indexer's statistics over the last `days` UTC days. */
export function useIndexerStats(days: number) {
  return useQuery({
    queryKey: indexerKeys.stats(days),
    queryFn: () => unwrap(api.GET("/api/v1/indexers/stats", { params: { query: { days } } })),
    placeholderData: keepPreviousData,
    refetchInterval: 60_000,
  });
}

/**
 * Whether a form field holds a whole number from `min` to `max`. The API's numbers are integers:
 * a decimal fails to parse there and only gets the generic "The request is not valid." back.
 */
export function wholeIn(text: string, min: number, max: number): boolean {
  const n = Number(text);
  return text.trim() !== "" && Number.isInteger(n) && n >= min && n <= max;
}

/** The field error for text that is not a whole number from `min` to `max`. */
export function wholeError(text: string, min: number, max: number): string | undefined {
  return wholeIn(text, min, max) ? undefined : `A whole number from ${min} to ${max}.`;
}

export const STATE_TEXT: Record<string, string> = {
  ok: "Working",
  degraded: "Backing off",
  disabled: "Disabled",
};

export const INDEXER_ERROR: Record<string, string> = {
  indexer_unreachable: "predatarr could not reach the indexer.",
  indexer_rate_limited: "The indexer says its request limit is reached.",
  indexer_auth_failed: "The indexer refused the API key. Replace it, then test the indexer.",
  indexer_error: "The indexer answered with an error.",
  indexer_response_too_large: "The indexer's answer was too large.",
  indexer_invalid_response: "The answer was not a Newznab/Torznab document.",
};

/** Why upstream calls failed, as the statistics page names them. */
export const FAILURE_TEXT: Record<string, string> = {
  timeout: "Timed out",
  indexer_unreachable: "Could not connect",
  indexer_rate_limited: "Rate limited",
  indexer_auth_failed: "API key refused",
  indexer_error: "Error answer",
  indexer_response_too_large: "Answer too large",
  indexer_invalid_response: "Not a Newznab/Torznab answer",
};

/** The kinds of upstream call, in the order the statistics page lists them. */
export const CALL_KIND_TEXT: Record<string, string> = {
  search: "Searches",
  rss: "RSS polls",
  caps: "Capabilities",
  grab: "Release downloads",
};

export const SYNC_LEVELS = [
  { value: "off", label: "Off", hint: "Nothing is written to the instance." },
  {
    value: "add_remove",
    label: "Add and remove",
    hint: "Creates missing entries and deletes the ones predatarr made and no longer wants.",
  },
  {
    value: "full",
    label: "Full",
    hint: "Also repairs entries that were changed in the instance.",
  },
] as const;

export const SYNC_ERROR: Record<string, string> = {
  proxy_url_required: "Enter the address the instance reaches predatarr at.",
  sync_off: "Index sync is off for this instance.",
  sync_confirm_required: "This sync would delete most of the entries predatarr made.",
  instance_unreachable: "predatarr could not reach the instance.",
  instance_auth_failed: "The instance refused predatarr's API key.",
};
