import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api, unwrap } from "../../api/client";
import { Button, Confirm } from "../../components/ui";
import { plural } from "../../lib/format";
import { refreshItemViews } from "./actions";
import { useAppKind } from "../../api/queries";
import { appOf, isWorks } from "../../lib/apps";

/**
 * Hunt a whole season, or every season, of a series with season searches. The list only holds the
 * rows loaded so far, so the server counts what the hunt covers when the dialog opens.
 */
export function GroupHuntButton({
  instanceId,
  seriesArrId,
  season,
  title,
}: {
  instanceId: number;
  seriesArrId: number;
  /** A season number (0 is the specials), or null for every season of the series. */
  season: number | null;
  title: string;
}) {
  const qc = useQueryClient();
  const [asked, setAsked] = useState(false);
  const body = (dryRun: boolean) => ({
    instance_id: instanceId,
    series_arr_id: seriesArrId,
    ...(season === null ? {} : { season }),
    dry_run: dryRun,
  });
  const count = useQuery({
    queryKey: ["group-hunt", instanceId, seriesArrId, season],
    enabled: asked,
    staleTime: 0,
    gcTime: 0,
    queryFn: () => unwrap(api.POST("/api/v1/items/group-hunt", { body: body(true) })),
  });
  const kind = useAppKind(instanceId);
  const app = appOf(kind);
  const works = isWorks(kind);
  const what =
    season === null ? `this ${app.title}` : season === 0 ? "the specials" : `season ${season}`;
  const c = count.data;
  const description = !c
    ? count.isError
      ? `The ${app.items} could not be counted.`
      : `Counting the ${app.items}…`
    : c.items === 0
      ? `No ${app.item} of ${what} needs a fix right now, or all of them are ignored or being searched.`
      : `${plural(c.items, app.item)} of ${what} ${c.items === 1 ? "needs" : "need"} a fix. ${app.name} gets ${works ? `one search per ${app.item}` : `${plural(c.searches, "season search", "season searches")} instead of one search per ${app.item}`}, which costs ${plural(c.searches, "search unit")}. Your limits still apply.`;
  return (
    <Confirm
      trigger={
        <Button size="sm" aria-label={`Hunt ${what} of ${title}`}>
          {season === null ? `Hunt ${app.title}` : "Hunt season"}
        </Button>
      }
      onOpen={() => {
        setAsked(true);
        void count.refetch();
      }}
      title={`Hunt ${what}?`}
      description={description}
      confirmLabel="Hunt"
      confirmVariant="primary"
      onConfirm={async () => {
        await unwrap(api.POST("/api/v1/items/group-hunt", { body: body(false) }));
        refreshItemViews(qc);
      }}
    />
  );
}
