import { Link } from "react-router";
import { useInstances, useTargets } from "../../api/queries";
import {
  buttonClass,
  Card,
  Chip,
  EmptyState,
  ErrorState,
  PageHeader,
  Skeleton,
  ui,
} from "../../components/ui";
import { formatRelative } from "../../lib/format";
import { summarize } from "./model";
import s from "./Targets.module.css";

export function TargetsPage() {
  const targets = useTargets();
  const instances = useInstances();
  const instanceName = (id: number) => instances.data?.find((i) => i.id === id)?.name ?? `#${id}`;

  return (
    <>
      <PageHeader
        title="Targets"
        description="What a file must have: audio and subtitle languages, and quality."
        actions={
          <Link className={buttonClass("primary")} to="/targets/new">
            + New target
          </Link>
        }
      />
      {targets.isPending && (
        <div className={s.list}>
          <Skeleton height="4rem" />
          <Skeleton height="4rem" />
        </div>
      )}
      {targets.isError && (
        <ErrorState error={targets.error} onRetry={() => void targets.refetch()} />
      )}
      {targets.data?.length === 0 && (
        <Card>
          <EmptyState
            title="No targets yet"
            action={
              <Link className={buttonClass("primary")} to="/targets/new">
                Create a target
              </Link>
            }
          >
            Start from the "German household" example and adjust it.
          </EmptyState>
        </Card>
      )}
      {targets.data && targets.data.length > 0 && (
        <ul className={s.list}>
          {targets.data.map((t) => (
            <li key={t.id}>
              <Card className={s.row}>
                <div className={s.rowMain}>
                  <h2 className={s.rowTitle}>
                    <Link to={`/targets/${t.id}`}>{t.name}</Link>
                  </h2>
                  <span className={ui.hint}>{summarize(t.definition)}</span>
                </div>
                <div className={s.rowMeta}>
                  {t.used_by.length > 0 ? (
                    <Chip tone="info" title={t.used_by.map(instanceName).join(", ")}>
                      Used by {t.used_by.length} {t.used_by.length === 1 ? "instance" : "instances"}
                    </Chip>
                  ) : (
                    <Chip tone="outline">Unused</Chip>
                  )}
                  <span className={ui.hint}>updated {formatRelative(t.updated_at)}</span>
                </div>
              </Card>
            </li>
          ))}
        </ul>
      )}
    </>
  );
}
