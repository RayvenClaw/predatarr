import { useQuery } from "@tanstack/react-query";
import { api, unwrap } from "../../api/client";
import type { Instance } from "../../api/queries";
import { Button, Card, Chip, ErrorText, Loading, RelTime, ui } from "../../components/ui";
import { arrErrorText } from "../../lib/format";
import s from "./Instances.module.css";
import { appName } from "../../lib/apps";

const AFFECTS: Record<string, string> = {
  search: "Searches find nothing",
  download: "Downloads fail",
  import: "Downloads are not imported",
  other: "No effect on predatarr",
};

const TONE: Record<string, "danger" | "warn" | "neutral"> = {
  error: "danger",
  warning: "warn",
  notice: "neutral",
};

const TYPE_TEXT: Record<string, string> = {
  error: "Error",
  warning: "Warning",
  notice: "Notice",
};

/** The *arr's own health checks (docs/specs/arr-health.md): read-only. */
export function HealthCard({ inst }: { inst: Instance }) {
  const app = appName(inst.kind);
  const health = useQuery({
    queryKey: ["health", inst.id],
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/instances/{id}/health", { params: { path: { id: inst.id } }, signal }),
      ),
  });
  const d = health.data;
  return (
    <Card aria-label={`Health (from ${app})`}>
      <h2 className={ui.cardTitle}>Health (from {app})</h2>
      <div className={s.stack}>
        {health.isPending && <Loading />}
        {d && d.items.length === 0 && <p className={ui.hint}>{app} reports no problems.</p>}
        {d?.gate && (
          <p className={ui.hint}>
            Automatic searches are held back:{" "}
            {d.gate_reason === "download_client"
              ? `${app} says no download client works, so a grab would have nowhere to go.`
              : d.gate_reason === "import"
                ? `${app} says it cannot import, so grabs would pile up in the queue.`
                : `${app} says it cannot search.`}{" "}
            Hunts you start still go out.
          </p>
        )}
        {d && d.items.length > 0 && (
          <ul className={ui.list} aria-label={`${app} health checks`}>
            {d.items.map((i) => (
              <li key={`${i.source}-${i.message}`}>
                <Chip tone={TONE[i.type] ?? "warn"}>{TYPE_TEXT[i.type] ?? i.type}</Chip>{" "}
                <strong>{AFFECTS[i.affects]}</strong>
                <br />
                <span>{i.message}</span>{" "}
                {i.wiki_url && (
                  <a href={i.wiki_url} target="_blank" rel="noreferrer noopener">
                    What to do
                  </a>
                )}
              </li>
            ))}
          </ul>
        )}
        {d && (
          <p className={ui.hint}>
            Read <RelTime at={d.fetched_at} />
            {d.last_error && ` · the last read failed: ${arrErrorText(d.last_error)}`}
          </p>
        )}
        <div className={ui.actions}>
          <Button size="sm" busy={health.isFetching} onClick={() => void health.refetch()}>
            Refresh
          </Button>
        </div>
        <ErrorText error={health.error} />
      </div>
    </Card>
  );
}
