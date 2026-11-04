import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import { api, unwrap, type Schemas } from "../../api/client";
import { Card, ui } from "../../components/ui";

type Problem = Schemas["Problem"];

const TEXT: Record<string, string> = {
  instance_paused: "is paused",
  instance_sync_failed: "could not sync its library",
  indexer_failing: "is failing",
  indexer_disabled: "refused the credentials and is waiting to retry",
  usenet_provider_paused: "is paused after repeated failures",
  disk_low: "Free disk space on the data volume is low",
  integrity_failed: "The database check found damage",
  backup_failed: "The last scheduled snapshot failed",
};

function describe(p: Problem): string {
  const what = TEXT[p.kind] ?? p.kind;
  return p.subject ? `${p.subject} ${what}` : what;
}

/** Everything that is wrong now, from the pages that used to show it separately. */
export function ProblemsCard() {
  const q = useQuery({
    queryKey: ["system", "problems"],
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/system/problems", { signal })),
    refetchInterval: 60_000,
  });
  if (!q.data || q.data.length === 0) return null;
  return (
    <Card aria-labelledby="problems-title">
      <h2 id="problems-title" className={ui.cardTitle}>
        Needs attention
      </h2>
      <ul>
        {q.data.map((p, i) => (
          <li key={`${p.kind}-${p.subject ?? ""}-${i}`}>
            <Link to={p.page}>{describe(p)}</Link>
          </li>
        ))}
      </ul>
    </Card>
  );
}
