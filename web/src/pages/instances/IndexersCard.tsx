import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import { api, unwrap } from "../../api/client";
import type { Instance } from "../../api/queries";
import { Card, Chip, ui } from "../../components/ui";

const LEVEL_TEXT = { off: "off", add_remove: "add and remove", full: "full" } as const;

/**
 * One line about the instance's indexers, and the way to the indexer pages. Indexer
 * management (links, sync level, proxy key) lives under "Indexers", not here.
 */
export function IndexersCard({ inst }: { inst: Instance }) {
  const links = useQuery({
    queryKey: ["instance-indexers", inst.id],
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/instances/{id}/indexers", { params: { path: { id: inst.id } }, signal }),
      ),
  });
  const sync = useQuery({
    queryKey: ["indexer-sync", inst.id],
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/instances/{id}/indexer-sync", {
          params: { path: { id: inst.id } },
          signal,
        }),
      ),
  });
  const linked = links.data?.filter((l) => l.enabled).length ?? 0;
  const synced = links.data?.filter((l) => l.arr_indexer_id != null).length ?? 0;
  return (
    <Card aria-label="Indexers">
      <h3 className={ui.cardTitle}>Indexers</h3>
      <p className={ui.hint}>
        {links.data ? (
          <>
            {linked} {linked === 1 ? "indexer" : "indexers"} linked, {synced} in the instance
            {sync.data ? (
              <>
                {" "}
                · sync{" "}
                <Chip tone={sync.data.level === "off" ? "neutral" : "ok"}>
                  {LEVEL_TEXT[sync.data.level]}
                </Chip>
              </>
            ) : null}
          </>
        ) : (
          "Indexers are managed on their own pages."
        )}
      </p>
      <p>
        <Link to="/indexers">Manage indexers</Link> · <Link to="/indexers/sync">Index sync</Link>
      </p>
    </Card>
  );
}
