import { Link } from "react-router";
import { useTargets } from "../../api/queries";
import {
  buttonClass,
  Card,
  Chip,
  EmptyState,
  ErrorState,
  PageHeader,
  RelTime,
  Skeleton,
  Skeletons,
  ui,
} from "../../components/ui";
import { summarize } from "./model";
import { UsedBy } from "./UsedBy";

export function TargetsPage() {
  const targets = useTargets();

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
        <Skeletons className={ui.list}>
          <Skeleton height="4rem" />
          <Skeleton height="4rem" />
        </Skeletons>
      )}
      {/* A failed refresh keeps the list; only a first load that failed has nothing to show. */}
      {targets.isError && !targets.data && (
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
        <ul className={ui.list}>
          {targets.data.map((t) => (
            <li key={t.id}>
              <Card className={ui.row}>
                <div className={ui.rowMain}>
                  <h2 className={ui.rowTitle}>
                    <Link to={`/targets/${t.id}`}>{t.name}</Link>
                  </h2>
                  <span className={ui.hint}>{summarize(t.definition)}</span>
                </div>
                <div className={ui.rowMeta}>
                  {t.used_by.length > 0 ? (
                    <span className={ui.hint}>
                      Used by <UsedBy ids={t.used_by} />
                    </span>
                  ) : (
                    <Chip tone="outline">Unused</Chip>
                  )}
                  <span className={ui.hint}>
                    updated <RelTime at={t.updated_at} />
                  </span>
                </div>
              </Card>
            </li>
          ))}
        </ul>
      )}
    </>
  );
}
