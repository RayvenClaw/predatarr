import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, unwrap } from "../../api/client";
import { keys } from "../../api/queries";
import { Button, ErrorText, ui } from "../../components/ui";
import { plural } from "../../lib/format";
import s from "./Downloads.module.css";

/** Where the names put the first episode of the *arr's season. */
function example(o: { name_season?: number | null; season: number; shift: number }) {
  const two = (n: number) => String(n).padStart(2, "0");
  // The lowest episode of the season whose number in the names is a real one.
  const episode = Math.max(1, 1 - o.shift);
  const named = episode + o.shift;
  const name = o.name_season == null ? String(named) : `S${two(o.name_season)}E${two(named)}`;
  return `${name} in names is S${two(o.season)}E${two(episode)}`;
}

/** The episode numberings confirmed on an import, each of which can be forgotten again. */
export function EpisodeOffsets({ instance }: { instance: number | null }) {
  const qc = useQueryClient();
  const key = [...keys.queue, "episode-offsets"];
  const q = useQuery({
    queryKey: key,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/queue/episode-offsets", { signal })),
  });
  const forget = useMutation({
    mutationFn: (id: number) =>
      unwrap(api.DELETE("/api/v1/queue/episode-offsets/{id}", { params: { path: { id } } })),
    onSettled: () => qc.invalidateQueries({ queryKey: key }),
  });
  const rows = (q.data ?? []).filter((o) => instance === null || o.instance_id === instance);
  if (rows.length === 0) return null;
  return (
    <details className={s.section}>
      <summary>{plural(rows.length, "confirmed episode numbering")}</summary>
      <ul className={ui.rows} aria-label="Confirmed episode numberings">
        {rows.map((o) => {
          const title = o.title ?? `Series #${o.series_arr_id}`;
          return (
            <li key={o.id} className={s.row}>
              <div className={s.head}>
                <strong>{title}</strong>
                <span className={ui.hint}>{o.instance_name}</span>
              </div>
              <span className={ui.muted}>{example(o)}</span>
              <div className={s.buttons}>
                <Button
                  size="sm"
                  busy={forget.isPending && forget.variables === o.id}
                  aria-label={`Forget the numbering of ${title}`}
                  onClick={() => forget.mutate(o.id)}
                >
                  Forget
                </Button>
              </div>
            </li>
          );
        })}
      </ul>
      {forget.isError && <ErrorText error={forget.error} />}
    </details>
  );
}
