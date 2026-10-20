import { useQuery } from "@tanstack/react-query";
import { api, unwrap } from "../api/client";
import { keys } from "../api/queries";
import { liveConnected } from "../lib/events";
import { useDiscoveryStatus } from "../pages/discovery/queries";

/** Without live updates the counts refresh this often; with them, events keep them current. */
const POLL_MS = 60_000;
const interval = () => (liveConnected() ? false : POLL_MS);

export interface NavCounts {
  /** Violations plus missing files across every instance, as the History page counts them. */
  findings?: number;
  /** Queue actions waiting for the user's decision. */
  downloads?: number;
  /** Announced shows waiting for review. */
  upcoming?: number;
}

/**
 * What waits for the user, for the badges in the navigation. Each query shares its cache key
 * with the page that shows the same data, so opening that page costs nothing extra.
 */
export function useNavCounts(): NavCounts {
  const stats = useQuery({
    queryKey: keys.stats,
    queryFn: () => unwrap(api.GET("/api/v1/stats")),
    refetchInterval: interval,
  });
  const proposed = useQuery({
    queryKey: [...keys.queue, "proposed", {}],
    queryFn: () =>
      unwrap(
        api.GET("/api/v1/queue/actions", { params: { query: { state: "proposed", limit: 200 } } }),
      ),
    refetchInterval: interval,
  });
  const discovery = useDiscoveryStatus();
  return {
    findings: stats.data?.reduce(
      (n, s) => n + (s.statuses.violation ?? 0) + (s.statuses.missing ?? 0),
      0,
    ),
    downloads: proposed.data?.length,
    upcoming: discovery.data?.counts.proposed,
  };
}
