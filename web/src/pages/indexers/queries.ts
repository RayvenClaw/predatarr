/** Data hooks and wording for the indexer pages (docs/specs/indexer-proxy.md §10.1). */
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { api, unwrap, type Schemas } from "../../api/client";
import type { Tone } from "../../components/ui";
import { formatCount } from "../../lib/format";
import { keys } from "../../api/queries";

export type Indexer = Schemas["IndexerOut"];
export type IndexerLink = Schemas["LinkOut"];
export type SyncSettings = Schemas["SyncSettingsOut"];
export type SyncPreview = Schemas["SyncPreview"];
export type SyncResult = Schemas["SyncResultOut"];
export type CacheStats = Schemas["CacheOut"];
export type ProxyKeyStatus = Schemas["ProxyKeyStatus"];
export type IndexerStats = Schemas["IndexerStatsOut"];
export type StatsDay = Schemas["StatsDayOut"];
export type IndexerOverlap = Schemas["IndexerOverlapOut"];
export type IndexerLimit = Schemas["IndexerLimitOut"];
export type Answers = Schemas["AnswersOut"];
export type AnswerCounts = Schemas["AnswerCountsOut"];
export type AnswerHour = Schemas["AnswerHourOut"];
export type AnswerGroup = Schemas["AnswerGroupOut"];

export const indexerKeys = {
  all: ["indexers"] as const,
  sync: keys.indexerSync,
  proxyKey: (instanceId: number) => ["proxy-key", instanceId] as const,
  cache: ["indexer-cache"] as const,
  stats: (range: StatsRange) => ["indexer-stats", range] as const,
  overlap: (days: number) => ["indexer-overlap", days] as const,
  answers: (f: { hours: number; instance: number | null; indexer: number | null }) =>
    ["indexer-answers", f] as const,
};

/**
 * Every indexer with its health, today's counts and links. No live event carries those (state,
 * backoff, queries today, a link's last sync), so a page showing them passes `poll`; a hidden tab
 * stays quiet, as TanStack does not poll in the background by default.
 */
export function useIndexers({ poll = false }: { poll?: boolean } = {}) {
  return useQuery({
    queryKey: indexerKeys.all,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/indexers", { signal })),
    refetchInterval: poll ? 30_000 : false,
  });
}

/** When a backed-off indexer is asked again; null once that time has passed. */
export function retryAt(ix: Pick<Indexer, "backoff_until">, now = Date.now() / 1000) {
  return ix.backoff_until && ix.backoff_until > now ? ix.backoff_until : null;
}

export function useSyncSettings(instanceId: number) {
  return useQuery({
    queryKey: indexerKeys.sync(instanceId),
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/instances/{id}/indexer-sync", {
          params: { path: { id: instanceId } },
          signal,
        }),
      ),
  });
}

/** How often the key's state is asked again while a sync is due to make the key. */
const KEY_POLL_MS = 3_000;

/**
 * Whether the instance has a key for its predatarr indexers. `syncMakesKey`: the saved level is
 * Add and remove or Full, so the next sync makes a missing key. That sync runs seconds after the
 * save or change that queued it (DEBOUNCE in src/indexers/syncer.rs) and nothing tells the page, so
 * while the server says there is no key this asks again, and stops at the first key. Never at Off,
 * where no sync runs; a hidden tab stays quiet, as TanStack does not poll in the background.
 */
export function useProxyKeyStatus(instanceId: number, { syncMakesKey = false } = {}) {
  return useQuery({
    queryKey: indexerKeys.proxyKey(instanceId),
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/instances/{id}/proxy-key", {
          params: { path: { id: instanceId } },
          signal,
        }),
      ),
    refetchInterval: (q) =>
      syncMakesKey && q.state.data?.configured === false ? KEY_POLL_MS : false,
  });
}

export function useCacheStats() {
  return useQuery({
    queryKey: indexerKeys.cache,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/cache", { signal })),
  });
}

/** A statistics range: whole UTC days, or hours (each entry then one hour). */
export type StatsRange = { days: number } | { hours: number };

/** Every indexer's statistics over the last UTC days or hours. */
export function useIndexerStats(range: StatsRange) {
  return useQuery({
    queryKey: indexerKeys.stats(range),
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/indexers/stats", { params: { query: range }, signal })),
    placeholderData: keepPreviousData,
    refetchInterval: 60_000,
  });
}

/** What each indexer alone brought over the last days (spec §8.3.1). */
export function useIndexerOverlap(days: number) {
  return useQuery({
    queryKey: indexerKeys.overlap(days),
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/indexers/overlap", { params: { query: { days } }, signal })),
    placeholderData: keepPreviousData,
    staleTime: 60_000,
  });
}

/** The last week per indexer, for the list: the shape of it changes slowly and costs a full count. */
export function useIndexerWeek() {
  const range = { days: 7 };
  return useQuery({
    queryKey: indexerKeys.stats(range),
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/indexers/stats", { params: { query: range }, signal })),
    staleTime: 5 * 60_000,
  });
}

/** predatarr's answers to the *arr per UTC hour (smart indexing statistics). */
export function useIndexerAnswers(f: {
  hours: number;
  instance: number | null;
  indexer: number | null;
}) {
  return useQuery({
    queryKey: indexerKeys.answers(f),
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/indexers/answers", {
          params: {
            query: {
              hours: f.hours,
              ...(f.instance !== null && { instance: f.instance }),
              ...(f.indexer !== null && { indexer: f.indexer }),
            },
          },
          signal,
        }),
      ),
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

/** "A whole number from 0 to 60,000.": the wording of every whole-number field's error. */
export const wholeText = (min: number, max: number) =>
  `A whole number from ${formatCount(min)} to ${formatCount(max)}.`;

/** The field error for text that is not a whole number from `min` to `max`. */
export function wholeError(text: string, min: number, max: number): string | undefined {
  return wholeIn(text, min, max) ? undefined : wholeText(min, max);
}

export const STATE_TEXT: Record<string, string> = {
  ok: "Working",
  degraded: "Backing off",
  disabled: "Key refused",
};

const STATE_TONE: Record<string, Tone> = { ok: "ok", degraded: "warn", disabled: "danger" };
const STATE_ICON: Record<string, string> = { ok: "✓", degraded: "!", disabled: "✕" };

/**
 * An indexer's status chip. Switching it off leaves its health state as it was (only a call
 * changes that), so "Off" comes first.
 */
export function indexerStatus(ix: Pick<Indexer, "enabled" | "state">): {
  tone: Tone;
  text: string;
  icon: string;
} {
  if (!ix.enabled) return { tone: "neutral", text: "Off", icon: "–" };
  return {
    tone: STATE_TONE[ix.state] ?? "neutral",
    text: STATE_TEXT[ix.state] ?? ix.state,
    icon: STATE_ICON[ix.state] ?? "?",
  };
}

export const INDEXER_ERROR: Record<string, string> = {
  indexer_unreachable: "predatarr could not reach the indexer.",
  indexer_rate_limited:
    "The indexer refused the request: too many in a short time, or its limit is reached.",
  query_limit_reached: "The request limit set here for the indexer was spent, so it was not asked.",
  indexer_auth_failed:
    "The indexer refused the API key. It is tried again later; if it stays refused, replace the key and test it.",
  indexer_error: "The indexer answered with an error.",
  indexer_response_too_large: "The indexer's answer was too large.",
  indexer_invalid_response: "The answer was not a Newznab/Torznab document.",
  indexer_link_refused: "predatarr refused the indexer's download link; the log says why.",
};

/** Where an answer came from, the same on the request log, its reports and the statistics. */
export const ORIGIN_TEXT: Record<string, string> = {
  hit: "From the cache",
  miss: "From the indexer",
  coalesced: "Shared an indexer call",
  stale: "Older copy, indexer failed",
  error: "Failed",
};

/** The search functions an indexer announces (its caps), named as a sentence reads them. */
const SEARCH_MODE: Record<string, string> = {
  search: "text",
  "tv-search": "TV",
  "movie-search": "movie",
};

/** "text, TV and movie search"; a function this page does not know reads out as it is. */
export function searchModes(modes: readonly string[]): string {
  const names = modes.map((m) => SEARCH_MODE[m] ?? m.replace(/-search$/, "").replace(/-/g, " "));
  return `${new Intl.ListFormat("en").format(names)} search`;
}

/** The release filter's rules (docs/specs/release-filter.md §5). */
export const RULES = {
  quality_not_allowed: "Quality not allowed",
  below_min_format_score: "Custom-format score too low",
  not_an_upgrade: "No upgrade of the file",
  size_limit: "Size outside the limits",
  release_profile: "Refused by a release profile",
  other_title: "Names another title than the one searched by id",
  other_film: "Another film: its year or season does not fit",
  bonus_disc: "A disc of extras, not the film",
  blocked_group: "Group left out for the title after an upgrade loop",
  imported_without_fix: "Already imported without fixing the item",
  removed_no_upgrade: "Its download was removed as no upgrade",
  removed_no_files: "Its download held no file to import",
} as const;

/** The wording of a rule, or its code for one this page does not know yet. */
export function ruleText(rule: string): string {
  return (RULES as Record<string, string | undefined>)[rule] ?? rule;
}

/** Why upstream calls failed, as the statistics page names them. */
export const FAILURE_TEXT: Record<string, string> = {
  timeout: "Timed out",
  indexer_unreachable: "Could not connect",
  indexer_rate_limited: "Rate limited",
  indexer_auth_failed: "API key refused",
  indexer_error: "Error answer",
  indexer_response_too_large: "Answer too large",
  indexer_invalid_response: "Not a Newznab/Torznab answer",
  indexer_link_refused: "Download link refused",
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
    hint: "Creates missing entries and deletes the ones predatarr made and no longer wants. Existing entries are not updated.",
  },
  {
    value: "full",
    label: "Full",
    hint: "Also keeps existing entries up to date (tags, categories, address and key) and repairs entries changed in the instance.",
  },
] as const;

export const SYNC_ERROR: Record<string, string> = {
  proxy_url_required: "Enter the address the instance reaches predatarr at.",
  sync_off: "Index sync is off for this instance.",
  sync_confirm_required: "This sync would delete most of the entries predatarr made.",
};
