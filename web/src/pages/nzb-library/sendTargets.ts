/** Where a release can be sent now (docs/specs/nzb-library.md, "Sending a release on"). */
import { useQuery } from "@tanstack/react-query";
import { api, unwrap, type Schemas } from "../../api/client";

export type SendTargets = Schemas["SendTargets"];

export const SEND_TARGETS = ["send-targets"] as const;

/**
 * The enabled download clients and the instances that allow a push. The Send buttons show only when
 * there is at least one, so a predatarr without either looks as it did.
 */
export function useSendTargets() {
  const q = useQuery({
    queryKey: SEND_TARGETS,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/send-targets", { signal })),
    staleTime: 60_000,
  });
  const targets = q.data;
  return { targets, any: !!targets && targets.clients.length + targets.arrs.length > 0 };
}
