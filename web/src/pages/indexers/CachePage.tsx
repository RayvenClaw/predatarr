import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api, unwrap } from "../../api/client";
import {
  Button,
  Card,
  Chip,
  Confirm,
  EmptyState,
  ErrorState,
  ErrorText,
  Field,
  Loading,
  PageHeader,
  Progress,
  Select,
  Tile,
  Tiles,
  ui,
  cx,
} from "../../components/ui";
import { formatBytes, formatCount, formatDuration, plural } from "../../lib/format";
import { HealthChip, HealthProblem, usageText } from "./Health";
import { indexerKeys, useCacheStats, useIndexers } from "./queries";
import s from "./Indexers.module.css";

const KINDS = [
  { value: "", label: "All kinds", what: "cached answers" },
  { value: "rss", label: "RSS polls", what: "cached RSS polls" },
  { value: "search", label: "Searches", what: "cached searches" },
  { value: "caps", label: "Capabilities", what: "cached capabilities" },
] as const;

/** Maximum ages offered, in minutes ("" = no maximum). */
const AGES = [
  { value: "", label: "No maximum (usual lifetimes)" },
  ...[15, 30, 60, 3 * 60, 6 * 60, 12 * 60, 24 * 60, 3 * 1440, 7 * 1440, 30 * 1440].map((m) => ({
    value: String(m),
    label: formatDuration(m * 60),
  })),
];

function MaxAge({ current }: { current: number | null }) {
  const qc = useQueryClient();
  const [age, setAge] = useState(current === null ? "" : String(current));
  const save = useMutation({
    mutationFn: () =>
      unwrap(
        api.PUT("/api/v1/cache/settings", {
          body: { max_age_minutes: age ? Number(age) : null },
        }),
      ),
    onSuccess: () => void qc.invalidateQueries({ queryKey: indexerKeys.cache }),
  });
  // A value set through the API that the list does not offer still shows.
  const options =
    age && !AGES.some((a) => a.value === age)
      ? [...AGES, { value: age, label: formatDuration(Number(age) * 60) }]
      : AGES;
  return (
    <Card aria-label="Maximum age">
      <form
        className={s.stack}
        onSubmit={(e) => {
          e.preventDefault();
          save.mutate();
        }}
      >
        <h2 className={cx(ui.cardTitle, ui.flush)}>Maximum age</h2>
        <div className={s.narrow}>
          <Field
            label="Delete cached answers older than"
            hint="Older answers are deleted and asked again from the indexer. Saving deletes the ones already older."
          >
            {(p) => (
              <Select
                {...p}
                value={age}
                onChange={(e) => {
                  setAge(e.target.value);
                  save.reset();
                }}
              >
                {options.map((a) => (
                  <option key={a.value} value={a.value}>
                    {a.label}
                  </option>
                ))}
              </Select>
            )}
          </Field>
        </div>
        <div className={ui.actions}>
          <Button type="submit" variant="primary" busy={save.isPending}>
            Save maximum age
          </Button>
          <span role="status">
            {save.data && (
              <Chip tone="ok" icon="✓">
                Saved · removed {formatCount(save.data.removed)}
              </Chip>
            )}
          </span>
        </div>
        <ErrorText error={save.error} />
      </form>
    </Card>
  );
}

export function CachePage() {
  const qc = useQueryClient();
  const stats = useCacheStats();
  const indexers = useIndexers({ poll: true });
  const [indexer, setIndexer] = useState("");
  const [kind, setKind] = useState("");
  const purge = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/cache/purge", {
          body: { ...(indexer ? { indexer_id: Number(indexer) } : {}), ...(kind ? { kind } : {}) },
        }),
      ),
    onSuccess: () => void qc.invalidateQueries({ queryKey: indexerKeys.cache }),
  });
  const d = stats.data;
  // The confirmation names what goes: with nothing chosen, that is the whole cache.
  const everything = !indexer && !kind;
  const whose = indexer
    ? `${indexers.data?.find((i) => String(i.id) === indexer)?.name ?? "this indexer"}'s`
    : "every indexer's";
  const what = KINDS.find((k) => k.value === kind)?.what ?? "cached answers";
  const limits = "The next searches go to the indexers and count against their limits.";
  return (
    <>
      <PageHeader
        crumbs={[{ label: "Smart indexing flow", to: "/smart-indexing" }]}
        title="Cache and health"
        description="Answers predatarr keeps so repeated searches do not reach your indexers."
      />
      {stats.isPending && <Loading />}
      {stats.isError && (
        <ErrorState stale={!!stats.data} error={stats.error} onRetry={() => void stats.refetch()} />
      )}
      {d && (
        <Tiles label="Cache size">
          <Tile label="Cached answers" value={formatCount(d.entries)} />
          <Tile
            label="Space used"
            value={formatBytes(d.bytes)}
            note={`of ${formatBytes(d.max_bytes)} allowed`}
          />
          <Tile label="Served from the cache" value={formatCount(d.hits)} note="times so far" />
        </Tiles>
      )}
      {d && <MaxAge current={d.max_age_minutes ?? null} />}
      <Card aria-label="Empty the cache">
        <div className={s.stack}>
          <h2 className={cx(ui.cardTitle, ui.flush)}>Empty the cache</h2>
          <div className={s.two}>
            <Field label="Indexer">
              {(p) => (
                <Select
                  {...p}
                  value={indexer}
                  onChange={(e) => {
                    setIndexer(e.target.value);
                    purge.reset();
                  }}
                >
                  <option value="">All indexers</option>
                  {indexers.data?.map((i) => (
                    <option key={i.id} value={i.id}>
                      {i.name}
                    </option>
                  ))}
                </Select>
              )}
            </Field>
            <Field label="Kind">
              {(p) => (
                <Select
                  {...p}
                  value={kind}
                  onChange={(e) => {
                    setKind(e.target.value);
                    purge.reset();
                  }}
                >
                  {KINDS.map((k) => (
                    <option key={k.value} value={k.value}>
                      {k.label}
                    </option>
                  ))}
                </Select>
              )}
            </Field>
          </div>
          <div className={ui.actions}>
            <Confirm
              trigger={<Button variant="danger">Empty selection</Button>}
              title={everything ? "Empty every cached answer?" : `Empty ${whose} ${what}?`}
              description={
                everything && d
                  ? `${plural(d.entries, "cached answer")} ${d.entries === 1 ? "is" : "are"} removed. ${limits}`
                  : limits
              }
              confirmLabel="Empty"
              onConfirm={() => purge.mutateAsync()}
            />
            <span role="status">
              {purge.data && (
                <Chip tone="ok" icon="✓">
                  Removed {formatCount(purge.data.removed)}
                </Chip>
              )}
            </span>
          </div>
          <ErrorText error={purge.error} />
        </div>
      </Card>
      <Card aria-label="Indexer health">
        <div className={s.stack}>
          <h2 className={cx(ui.cardTitle, ui.flush)}>Indexer health</h2>
          {indexers.isPending && <Loading />}
          {indexers.isError && !indexers.data && (
            <ErrorState error={indexers.error} onRetry={() => void indexers.refetch()} />
          )}
          {indexers.data?.length === 0 && <EmptyState title="No indexers yet" />}
          {!!indexers.data?.length && (
            <ul className={cx(ui.list, ui.divided)}>
              {indexers.data.map((i) => (
                <li key={i.id}>
                  <span className={ui.rowMain}>
                    {/* The state beside the name it belongs to, not at the far edge of the row. */}
                    <span className={s.healthHead}>
                      <span className={ui.rowTitle}>{i.name}</span>
                      <HealthChip ix={i} />
                    </span>
                    {i.queries_per_day ? (
                      <Progress
                        value={i.queries_unit === "day" ? i.queries_today : i.queries_used}
                        max={i.queries_per_day}
                        label={`${i.name}: searches used ${i.queries_unit === "day" ? "today" : i.queries_unit === "hour" ? "this hour" : "in the last 24 hours"}`}
                      />
                    ) : null}
                    <span>{usageText(i)}</span>
                    <HealthProblem ix={i} />
                  </span>
                </li>
              ))}
            </ul>
          )}
        </div>
      </Card>
    </>
  );
}
