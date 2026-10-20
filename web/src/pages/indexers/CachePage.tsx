import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api, unwrap } from "../../api/client";
import {
  Button,
  Card,
  Chip,
  Confirm,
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
import { formatBytes, formatCount } from "../../lib/format";
import { indexerKeys, STATE_TEXT, useCacheStats, useIndexers } from "./queries";
import s from "./Indexers.module.css";

const KINDS = [
  { value: "", label: "Every kind" },
  { value: "rss", label: "RSS polls" },
  { value: "search", label: "Searches" },
  { value: "caps", label: "Capabilities" },
] as const;

export function CachePage() {
  const qc = useQueryClient();
  const stats = useCacheStats();
  const indexers = useIndexers();
  const [indexer, setIndexer] = useState("");
  const [kind, setKind] = useState("");
  const purge = useMutation({
    mutationFn: (all: boolean) =>
      unwrap(
        api.POST("/api/v1/cache/purge", {
          body: all
            ? {}
            : { ...(indexer ? { indexer_id: Number(indexer) } : {}), ...(kind ? { kind } : {}) },
        }),
      ),
    onSuccess: () => void qc.invalidateQueries({ queryKey: indexerKeys.cache }),
  });
  const d = stats.data;
  return (
    <>
      <PageHeader
        crumbs={[{ label: "Indexers", to: "/indexers" }]}
        title="Cache and health"
        description="Answers predatarr keeps so repeated searches do not reach your indexers."
      />
      {stats.isPending && <Loading />}
      {stats.isError && <ErrorState error={stats.error} onRetry={() => void stats.refetch()} />}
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
      <Card aria-label="Empty the cache">
        <div className={s.stack}>
          <h2 className={cx(ui.cardTitle, ui.flush)}>Empty the cache</h2>
          <div className={s.two}>
            <Field label="Indexer">
              {(p) => (
                <Select {...p} value={indexer} onChange={(e) => setIndexer(e.target.value)}>
                  <option value="">Every indexer</option>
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
                <Select {...p} value={kind} onChange={(e) => setKind(e.target.value)}>
                  {KINDS.map((k) => (
                    <option key={k.value} value={k.value}>
                      {k.label}
                    </option>
                  ))}
                </Select>
              )}
            </Field>
          </div>
          <div className={s.actions}>
            <Confirm
              trigger={<Button variant="danger">Empty selection</Button>}
              title="Empty these cached answers?"
              description="The next searches go to the indexers and count against their limits."
              confirmLabel="Empty"
              onConfirm={() => purge.mutateAsync(false)}
            />
            {purge.data && (
              <Chip tone="ok" icon="✓">
                Removed {purge.data.removed}
              </Chip>
            )}
          </div>
          <ErrorText error={purge.error} />
        </div>
      </Card>
      <Card aria-label="Indexer health">
        <div className={s.stack}>
          <h2 className={cx(ui.cardTitle, ui.flush)}>Indexer health</h2>
          {indexers.data?.length === 0 && <p className={ui.muted}>No indexers yet.</p>}
          <ul className={cx(ui.list, ui.divided)}>
            {indexers.data?.map((i) => (
              <li key={i.id} className={ui.row}>
                <span className={ui.rowMain}>
                  <span className={ui.rowTitle}>{i.name}</span>
                  {i.queries_per_day ? (
                    <Progress
                      value={i.queries_today}
                      max={i.queries_per_day}
                      label={`${i.name}: queries used today`}
                    />
                  ) : null}
                  <span>
                    Queries today: {i.queries_today}
                    {i.queries_per_day ? ` of ${i.queries_per_day}` : " (no limit)"} · downloads:{" "}
                    {i.grabs_today}
                    {i.grabs_per_day ? ` of ${i.grabs_per_day}` : " (no limit)"}
                  </span>
                </span>
                <Chip tone={i.state === "ok" ? "ok" : i.state === "degraded" ? "warn" : "danger"}>
                  {STATE_TEXT[i.state] ?? i.state}
                </Chip>
              </li>
            ))}
          </ul>
        </div>
      </Card>
    </>
  );
}
