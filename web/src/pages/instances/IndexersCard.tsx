import { useQuery } from "@tanstack/react-query";
import { keys } from "../../api/queries";
import { Link } from "react-router";
import { api, unwrap } from "../../api/client";
import type { Instance } from "../../api/queries";
import { Card, Chip, ErrorText, ui } from "../../components/ui";
import { formatCount, plural } from "../../lib/format";
import s from "./Instances.module.css";

const LEVEL_TEXT = { off: "Off", add_remove: "Add and remove", full: "Full" } as const;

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
    queryKey: keys.indexerSync(inst.id),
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
      <h2 className={ui.cardTitle}>Indexers</h2>
      <p className={ui.hint}>
        {links.data ? (
          <>
            {plural(linked, "indexer")} linked, {formatCount(synced)} in{" "}
            {inst.kind === "radarr" ? "Radarr" : "Sonarr"}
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
          !links.isError && "Indexers are managed on their own pages."
        )}
      </p>
      <ErrorText error={links.error} />
      <p className={s.after}>
        <Link to="/indexers">Manage indexers</Link> · <Link to="/indexers/sync">Index sync</Link>
      </p>
    </Card>
  );
}
