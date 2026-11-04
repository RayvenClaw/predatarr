import { useQuery } from "@tanstack/react-query";
import { api, unwrap } from "../api/client";
import { keys } from "../api/queries";
import { useLiveStatus } from "../lib/events";
import { useDiscoveryStatus } from "../pages/discovery/status";

/** Without live updates the counts refresh this often; with them, events keep them current. */
const POLL_MS = 60_000;

export interface NavCounts {
  /** Violations plus missing files across every instance, as the History page counts them. */
  findings?: number;
  /** Queue actions waiting for the user's decision. */
  downloads?: number;
  /** Announced shows waiting for review. */
  upcoming?: number;
}

/**
 * What waits for the user, for the badges in the navigation and the dashboard. The server counts;
 * the stats and discovery queries share their cache key with the pages that show the same data.
 */
export function useNavCounts({ fetchStats = true }: { fetchStats?: boolean } = {}): NavCounts {
  // Read while rendering, so a dropped stream starts the polling at once.
  const interval = useLiveStatus() === "open" ? false : POLL_MS;
  const stats = useQuery({
    queryKey: keys.stats,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/stats", { signal })),
    refetchInterval: interval,
    // A page that loads the counts itself (the dashboard) reads them here without asking again.
    enabled: fetchStats,
  });
  const proposed = useQuery({
    queryKey: [...keys.queue, "pending"],
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/queue/pending", { signal })),
    refetchInterval: interval,
  });
  const discovery = useDiscoveryStatus();
  return {
    findings: stats.data?.reduce(
      (n, s) => n + (s.statuses.violation ?? 0) + (s.statuses.missing ?? 0),
      0,
    ),
    // Proposals to decide on, and downloads that stopped moving (a look decides what to do).
    downloads: proposed.data && proposed.data.proposed + proposed.data.no_progress,
    // The server lists only the states that hold something: none listed here means none.
    upcoming: discovery.data && (discovery.data.counts.proposed ?? 0),
  };
}
