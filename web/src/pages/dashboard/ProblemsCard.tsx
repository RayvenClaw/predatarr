import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import { api, unwrap, type Schemas } from "../../api/client";
import { keys } from "../../api/queries";
import { Card, Chip, ErrorState, ui } from "../../components/ui";
import { SYNC_ERROR_LABEL } from "../../lib/format";
import { INDEXER_ERROR } from "../indexers/queries";
import styles from "./Dashboard.module.css";

type Problem = Schemas["Problem"];

const TEXT: Record<string, string> = {
  instance_paused: "is paused",
  instance_sync_failed: "could not sync its library",
  indexer_failing: "is failing",
  indexer_disabled: "refused the credentials and is waiting to retry",
  indexer_limited: "has used up its searches",
  download_client_held: "waits for its download client",
  unclean_stop: "predatarr restarted after it ended unexpectedly",
  usenet_provider_paused: "is paused after repeated failures",
  disk_low: "Free disk space on the data volume is low",
  integrity_failed: "The database check found damage",
  backup_failed: "The last scheduled snapshot failed",
  arr_health_gate: "holds automatic searches back (its health list)",
  library_held: "was not updated: the last sync looked wrong",
  certificate_expiring: "The TLS certificate needs renewing",
  account_expiring: "nears the end date of its paid account",
};

/** The server's fixed reason codes, per kind; one it does not know is shown as it is. */
const DETAIL: Record<string, Record<string, string>> = {
  instance_paused: {
    auth_failed: "The instance rejected the API key.",
    user: "Paused by hand.",
  },
  instance_sync_failed: SYNC_ERROR_LABEL,
  indexer_failing: INDEXER_ERROR,
  indexer_disabled: INDEXER_ERROR,
  indexer_limited: {
    limit_reached: "Searches get only cached answers until midnight UTC.",
    learned_limit_reached:
      "The limit was learned from the indexer's answers. Searches get only cached answers until midnight UTC.",
    window_limit_reached: "Searches get only cached answers until its limit has room again.",
  },
  download_client_held: {
    paused: "The client is paused: downloads wait, and so do automatic searches.",
    disk_full: "The client is out of disk space: downloads wait, and so do automatic searches.",
  },
  unclean_stop: {
    panic: "It crashed. The status under Settings, System has the message.",
    failed: "It gave up with an error. The status under Settings, System has it.",
    lost: "It was killed, ran out of memory or lost power.",
  },
  usenet_provider_paused: {
    open: "Not answering; it is tried again soon.",
    half_open: "Being tried again.",
  },
  backup_failed: {
    disk_full: "The disk is full.",
    failed: "The log says why.",
  },
  certificate_expiring: {
    expiring: "It ends within 14 days.",
    expired: "It has expired.",
  },
  account_expiring: {
    expiring: "The date you entered is within 14 days. Renew the account, or change the date.",
    expired: "The date you entered has passed. Renew the account, or change the date.",
  },
  library_held: {
    files: "Many files were reported missing at once.",
    items: "Far fewer items were returned than are stored.",
  },
  arr_health_gate: {
    indexers: "It reports that no indexer can search.",
    download_client: "It reports that no download client works.",
    import: "It reports that it cannot import.",
  },
};

function detail(p: Problem): string | undefined {
  if (!p.detail) return undefined;
  return DETAIL[p.kind]?.[p.detail] ?? p.detail;
}

function describe(p: Problem): string {
  const what = TEXT[p.kind] ?? p.kind;
  return p.subject ? `${p.subject} ${what}` : what;
}

/** Everything that is wrong now, from the pages that used to show it separately. */
export function ProblemsCard() {
  const q = useQuery({
    queryKey: keys.problems,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/system/problems", { signal })),
    refetchInterval: 60_000,
  });
  if (q.isError && !q.data)
    return (
      <Card aria-labelledby="problems-title">
        <h2 id="problems-title" className={ui.cardTitle}>
          Needs attention
        </h2>
        <ErrorState
          title="Could not check for problems"
          error={q.error}
          onRetry={() => void q.refetch()}
        />
      </Card>
    );
  if (!q.data || q.data.length === 0) return null;
  return (
    <Card aria-labelledby="problems-title">
      <h2 id="problems-title" className={ui.cardTitle}>
        Needs attention
      </h2>
      <ul className={styles.problems}>
        {q.data.map((p, i) => {
          const why = detail(p);
          return (
            <li key={`${p.kind}-${p.subject ?? ""}-${i}`}>
              {p.severity === "error" ? (
                <Chip tone="danger" icon="✕">
                  Error
                </Chip>
              ) : (
                <Chip tone="warn" icon="⚠">
                  Warning
                </Chip>
              )}
              <span>
                <Link to={p.page}>{describe(p)}</Link>
                {why && <span className={ui.hint}> {why}</span>}
              </span>
            </li>
          );
        })}
      </ul>
    </Card>
  );
}
