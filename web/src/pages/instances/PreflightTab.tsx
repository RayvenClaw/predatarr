import { useQuery } from "@tanstack/react-query";
import { keys } from "../../api/queries";
import { api, unwrap } from "../../api/client";
import type { Instance } from "../../api/queries";
import {
  Alert,
  Card,
  Chip,
  EmptyState,
  ErrorState,
  Lang,
  Loading,
  cx,
  ui,
  Table,
} from "../../components/ui";
import { BLOCKED_LABEL, formatCount, label, plural, WARNING_LABEL } from "../../lib/format";
import { isMain } from "../../lib/apps";
import { DelayPanel } from "./DelayPanel";
import { ExtraFilesFix } from "./ExtraFilesFix";
import { PropersFix } from "./PropersFix";
import { FormatsPanel } from "./FormatsPanel";
import s from "./Instances.module.css";

export function PreflightTab({ inst }: { inst: Instance }) {
  const q = useQuery({
    queryKey: keys.preflight(inst.id),
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/instances/{id}/preflight", { params: { path: { id: inst.id } }, signal }),
      ),
  });
  if (q.isPending) return <Loading />;
  // A failed refresh (each status change refetches) keeps the matrix; only a first load that
  // failed has nothing to show.
  if (q.isError && !q.data) return <ErrorState error={q.error} onRetry={() => void q.refetch()} />;
  const report = q.data;
  if (!report.loaded) {
    return (
      <Card>
        <EmptyState title="Not checked yet">
          The preflight runs on every sync. Sync the instance once to see it.
        </EmptyState>
      </Card>
    );
  }

  // Three cards: in one, the check's table followed the delay's warnings without a heading and
  // read as part of them.
  return (
    <div className={s.stack}>
      {isMain(inst.kind) && (
        <>
          <Card>
            <FormatsPanel inst={inst} />
          </Card>
          <Card>
            <DelayPanel inst={inst} />
          </Card>
        </>
      )}
      <Card className={s.stack} aria-labelledby="preflight-check">
        <h2 id="preflight-check" className={cx(ui.cardTitle, ui.flush)}>
          Profile check
        </h2>
        <p className={ui.hint}>
          A search only helps if the *arr will download and import the fixing release as an upgrade.
          Each row checks one quality profile against one language your targets require.
        </p>
        {report.warnings.map((w) => (
          <Alert key={w} tone="warn" icon="⚠">
            <strong>{label(BLOCKED_LABEL, w)}</strong>
            <span>{WARNING_LABEL[w] ?? w}</span>
            {w === "propers_preferred" && (
              <>
                <span>
                  {plural(report.held_by_revision, "item")} with the wrong audio{" "}
                  {report.held_by_revision === 1 ? "waits" : "wait"} behind such a file now.
                </span>
                <PropersFix instanceId={inst.id} name={inst.name} />
              </>
            )}
            {w === "extras_not_imported" && <ExtraFilesFix inst={inst} />}
          </Alert>
        ))}
        {report.rows.length === 0 ? (
          <EmptyState title="Nothing to check">
            No assigned target requires a language yet.
          </EmptyState>
        ) : (
          <div className={ui.tableWrap}>
            <Table>
              <caption className="visually-hidden">
                Preflight matrix: quality profile × language
              </caption>
              <thead>
                <tr>
                  <th scope="col">Profile</th>
                  <th scope="col">Language</th>
                  <th scope="col">Items</th>
                  <th scope="col">Result</th>
                  <th scope="col">Why / how to fix</th>
                </tr>
              </thead>
              <tbody>
                {report.rows.map((r) => (
                  <tr key={`${r.profile_id}-${r.language}`}>
                    <th scope="row" className={ui.nowrap}>
                      {r.profile_name}
                    </th>
                    <td className={ui.nowrap}>
                      <Lang code={r.language} /> {r.language_name}
                    </td>
                    <td>{formatCount(r.items)}</td>
                    <td>
                      {r.ok ? (
                        <Chip tone="ok" icon="✓">
                          OK
                        </Chip>
                      ) : (
                        <Chip tone="danger" icon="✕">
                          Blocked
                        </Chip>
                      )}
                    </td>
                    <td className={ui.cellLong}>
                      <div className={s.why}>
                        {r.reason && <strong>{label(BLOCKED_LABEL, r.reason)}</strong>}
                        {r.fix && <span>{r.fix}</span>}
                        <span className={ui.hint}>
                          Upgrades {r.upgrade_allowed ? "allowed" : "disabled"} · cutoff score{" "}
                          {formatCount(r.cutoff_format_score)}
                          {r.language_formats.length > 0 &&
                            ` · formats: ${r.language_formats.join(", ")}`}
                        </span>
                      </div>
                    </td>
                  </tr>
                ))}
              </tbody>
            </Table>
          </div>
        )}
      </Card>
    </div>
  );
}
