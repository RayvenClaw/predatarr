import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { Link } from "react-router";
import { api, ApiError, unwrap } from "../../api/client";
import { useInstances } from "../../api/queries";
import { KindChips, StatusChip } from "../../components/StatusChips";
import {
  Card,
  Chip,
  Field,
  Lang,
  RequestId,
  Select,
  Skeleton,
  Spinner,
  ui,
  Button,
} from "../../components/ui";
import { useDebounced } from "../../lib/hooks";
import { formatCount, itemTitle, KIND_LABEL, label, plural } from "../../lib/format";
import type { TargetDef } from "./model";
import s from "./Targets.module.css";

/** Dry-run of the current definition, debounced so typing does not flood the server. */
/** Sample rows shown before "Show all": violations come first, so these are the telling ones. */
export const SAMPLE_SHOWN = 10;

export function PreviewPanel({ def, valid }: { def: TargetDef; valid: boolean }) {
  const instances = useInstances();
  const [instanceId, setInstanceId] = useState<number | null>(null);
  const [allSamples, setAllSamples] = useState(false);
  // The result does not depend on the name (the server only checks that it is well formed), so
  // a fixed one keeps typing a name from re-running the whole library. Validity is debounced
  // with the definition: a definition that was invalid when it settled is never sent.
  const live = valid ? JSON.stringify({ ...def, name: "Preview" }) : null;
  const debounced = useDebounced(live, 400);
  const settled = debounced === live;

  const preview = useQuery({
    queryKey: ["preview", debounced, instanceId],
    // A superseded preview (the definition changed again) is cancelled, not run to the end.
    queryFn: ({ signal }) =>
      unwrap(
        api.POST("/api/v1/targets/preview", {
          body: {
            definition: JSON.parse(debounced as string) as TargetDef,
            instance_id: instanceId,
          },
          signal,
        }),
      ),
    enabled: debounced !== null,
    placeholderData: keepPreviousData,
    retry: false,
    staleTime: 30_000,
  });
  const data = preview.data;
  const updating = valid && (!settled || preview.isFetching);
  // What screen readers hear after an edit: a line, not the counts and sample rows below, which
  // change with every edit.
  let summary = "";
  if (!valid) summary = "Fix the highlighted problems to see the preview.";
  else if (preview.isError)
    summary = `Preview failed: ${preview.error instanceof ApiError ? preview.error.message : "something went wrong."}`;
  else if (data && !updating) {
    const violations = data.statuses.find((c) => c.key === "violation")?.count ?? 0;
    summary = `${plural(data.total, "item")} evaluated, ${plural(violations, "violation")}.`;
  }

  return (
    <Card className={s.preview} aria-labelledby="preview-title">
      <div className={ui.cardHeader}>
        <h2 id="preview-title" className={s.previewTitle}>
          Live preview
        </h2>
        {updating && <Spinner />}
      </div>
      <p className="visually-hidden" role="status">
        {summary}
      </p>
      <Field label="Evaluate against">
        {(p) => (
          <Select
            {...p}
            value={instanceId ?? ""}
            onChange={(e) => setInstanceId(e.target.value ? Number(e.target.value) : null)}
          >
            <option value="">All instances</option>
            {instances.data?.map((i) => (
              <option key={i.id} value={i.id}>
                {i.name}
              </option>
            ))}
          </Select>
        )}
      </Field>

      <div className={s.previewBody}>
        {!valid && <p className={ui.muted}>Fix the highlighted problems to see the preview.</p>}
        {valid && preview.isError && (
          <p className={ui.errorText}>
            <span>
              {preview.error instanceof ApiError ? preview.error.message : "Preview failed."}
            </span>
            <RequestId error={preview.error} />
          </p>
        )}
        {valid && preview.isPending && !preview.isError && <Skeleton height="8rem" />}
        {valid && data && !preview.isError && (
          <>
            <p className={s.total}>
              <strong>{formatCount(data.total)}</strong> {data.total === 1 ? "item" : "items"}{" "}
              evaluated
            </p>
            <ul className={s.countList} aria-label="By status">
              {data.statuses.map((c) => (
                <li key={c.key}>
                  <StatusChip status={c.key} /> <span>{formatCount(c.count)}</span>
                </li>
              ))}
            </ul>
            {data.kinds.length > 0 && (
              <ul className={s.countList} aria-label="By violation kind">
                {data.kinds.map((c) => (
                  <li key={c.key}>
                    <Chip tone="neutral">{label(KIND_LABEL, c.key)}</Chip>{" "}
                    <span>{formatCount(c.count)}</span>
                  </li>
                ))}
              </ul>
            )}
            {data.samples.length > 0 ? (
              <>
                <h3 className={s.sampleTitle}>Sample ({data.samples.length}, violations first)</h3>
                <ul className={s.samples}>
                  {(allSamples ? data.samples : data.samples.slice(0, SAMPLE_SHOWN)).map((x) => (
                    <li key={x.item_id} className={s.sample}>
                      <Link to={`/findings?item=${x.item_id}`} className={s.sampleName}>
                        {itemTitle({
                          media: x.season != null ? "episode" : "movie",
                          title: x.title,
                          season: x.season,
                          episode: x.episode,
                        })}
                      </Link>
                      <span className={s.sampleMeta}>
                        <StatusChip status={x.status} />
                        <KindChips status={x.status} kinds={x.kinds} />
                        {x.audio.length > 0 && (
                          <span className={s.langs}>
                            <span className={ui.hint}>audio</span>
                            {x.audio.map((l) => (
                              <Lang key={l} code={l} />
                            ))}
                          </span>
                        )}
                        {x.subtitles.length > 0 && (
                          <span className={s.langs}>
                            <span className={ui.hint}>subs</span>
                            {x.subtitles.map((l) => (
                              <Lang key={l} code={l} />
                            ))}
                          </span>
                        )}
                      </span>
                    </li>
                  ))}
                </ul>
                {data.samples.length > SAMPLE_SHOWN && (
                  <Button
                    size="sm"
                    variant="ghost"
                    className={s.showAll}
                    onClick={() => setAllSamples((v) => !v)}
                  >
                    {allSamples ? "Show fewer" : `Show all ${data.samples.length}`}
                  </Button>
                )}
              </>
            ) : (
              <p className={ui.muted}>No items to show. Sync an instance first.</p>
            )}
          </>
        )}
      </div>
    </Card>
  );
}
