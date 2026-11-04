import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api, unwrap } from "../../api/client";
import { keys } from "../../api/queries";
import { Button, Confirm } from "../../components/ui";
import { plural } from "../../lib/format";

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
  const what = season === null ? "this series" : season === 0 ? "the specials" : `season ${season}`;
  const c = count.data;
  const description = !c
    ? count.isError
      ? "The episodes could not be counted."
      : "Counting the episodes…"
    : c.items === 0
      ? `No episode of ${what} needs a fix right now, or all of them are ignored or being searched.`
      : `${plural(c.items, "episode")} of ${what} need a fix. Sonarr gets ${plural(c.searches, "season search", "season searches")} instead of one search per episode, which costs ${plural(c.searches, "search unit")}. Your limits still apply.`;
  return (
    <Confirm
      trigger={
        <Button size="sm" aria-label={`Hunt ${what} of ${title}`}>
          {season === null ? "Hunt series" : "Hunt season"}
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
        void qc.invalidateQueries({ queryKey: keys.items });
        void qc.invalidateQueries({ queryKey: keys.stats });
      }}
    />
  );
}
