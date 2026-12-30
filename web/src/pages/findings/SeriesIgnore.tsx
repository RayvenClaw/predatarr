/** Ignore the whole series of an episode, future episodes included, and undo it (SPEC §4.5). */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api, unwrap } from "../../api/client";
import { keys, useAppKind, type ItemDetail } from "../../api/queries";
import { Button, ErrorText, RelTime, ui } from "../../components/ui";
import { inSentence } from "../../lib/format";
import { IgnoreDialog } from "./IgnoreDialog";
import { oneLine, refreshItemViews, type IgnoreOptions } from "./actions";
import { appOf, capital } from "../../lib/apps";

export function SeriesIgnore({ item, detail }: { item: ItemDetail["item"]; detail: ItemDetail }) {
  const qc = useQueryClient();
  const [open, setOpen] = useState(false);
  const app = appOf(useAppKind(item.instance_id));
  const current = detail.series_ignore;
  const path = { id: item.instance_id, series: item.series_arr_id ?? 0 };
  const refresh = () => {
    refreshItemViews(qc);
    void qc.invalidateQueries({ queryKey: keys.seriesIgnores });
  };
  const ignore = useMutation({
    mutationFn: (o: IgnoreOptions) =>
      unwrap(
        api.PUT("/api/v1/instances/{id}/series/{series}/ignore", {
          params: { path },
          // One line, as the server takes it (and as the bulk ignore sends it).
          body: { until: o.until, reason: oneLine(o.reason ?? "") || undefined },
        }),
      ),
    onSuccess: () => {
      setOpen(false);
      refresh();
    },
  });
  const undo = useMutation({
    mutationFn: () =>
      unwrap(api.DELETE("/api/v1/instances/{id}/series/{series}/ignore", { params: { path } })),
    onSuccess: refresh,
  });

  return (
    <div className={ui.actions}>
      {current ? (
        <>
          <span className={ui.muted}>
            {capital(app.title)} ignored
            {current.until ? (
              <>
                {" "}
                until <RelTime at={current.until} upcoming />
              </>
            ) : (
              ""
            )}
            {current.reason ? `: ${inSentence(current.reason)}` : ""}. Later {app.items} are ignored
            too.
          </span>
          <Button
            size="sm"
            busy={undo.isPending}
            disabled={undo.isPending}
            onClick={() => undo.mutate()}
          >
            Unignore {app.title}
          </Button>
        </>
      ) : (
        <Button size="sm" onClick={() => setOpen(true)}>
          Ignore {app.title}…
        </Button>
      )}
      {/* Mounted only while open, like the drawer's and the bulk bar's: each opening starts
          with no reason, no date and no error from the last try. */}
      {open && (
        <IgnoreDialog
          count={1}
          series={app}
          open
          onOpenChange={(o) => {
            setOpen(o);
            if (!o) ignore.reset();
          }}
          onConfirm={(o) => ignore.mutate(o)}
          busy={ignore.isPending}
          error={ignore.error}
        />
      )}
      <ErrorText error={undo.error} />
    </div>
  );
}
