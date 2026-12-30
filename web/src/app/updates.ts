import { useQuery } from "@tanstack/react-query";
import { api, unwrap } from "../api/client";

export const REPOSITORY = "https://github.com/RayvenClaw/predatarr";
/** The check for new versions; what "What's new" shows is kept below it. */
export const UPDATES = ["system", "updates"];

/** What runs, whether something newer is out, and whether this user has seen what is new here. */
export function useUpdates() {
  return useQuery({
    queryKey: UPDATES,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/system/updates", { signal })),
    // The server asks once a day; a tab left open for days should still hear of it.
    refetchInterval: 3_600_000,
  });
}
