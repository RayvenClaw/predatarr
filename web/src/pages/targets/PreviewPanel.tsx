import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { InstanceSelect } from "../../components/InstanceSelect";
import { useId, useState } from "react";
import { Link } from "react-router";
import { api, errorMessage, unwrap, type Schemas } from "../../api/client";
import { KindChips, StatusChip } from "../../components/StatusChips";
import {
  Card,
  Chip,
  Field,
  Lang,
  RequestId,
  Skeleton,
  Spinner,
  ui,
  Button,
} from "../../components/ui";
import { useDebounced } from "../../lib/hooks";
import { formatCount, itemTitle, KIND_LABEL, label, plural } from "../../lib/format";
import type { TargetDef } from "./model";
import s from "./Targets.module.css";

/** Sample rows shown before "Show all": violations come first, so these are the telling ones. */
export const SAMPLE_SHOWN = 10;

/** What saving changes for the items that use the target: how many flip, and what that costs. */
function Change({ change: c }: { change: Schemas["PreviewChange"] }) {
  const nothing = c.new_findings + c.cleared + c.changed === 0;
  return (
    <section aria-label="What saving changes" className={s.change}>
      <h3 className={s.sampleTitle}>What saving changes</h3>
      {nothing ? (
        <p className={ui.muted}>
          Nothing: the {plural(c.items, "item")} using this target{" "}
          {c.items === 1 ? "keeps its" : "keep their"} status.
        </p>
      ) : (
        <>
          <ul className={s.countList}>
            {c.new_findings > 0 && (
              <li>
                <Chip tone="danger">Newly need fixing</Chip>{" "}
                <span>{formatCount(c.new_findings)}</span>
              </li>
            )}
            {c.cleared > 0 && (
              <li>
                <Chip tone="ok">No longer need fixing</Chip> <span>{formatCount(c.cleared)}</span>
              </li>
            )}
            {c.changed > 0 && (
              <li>
                <Chip tone="neutral">Need fixing for another reason</Chip>{" "}
                <span>{formatCount(c.changed)}</span>
              </li>
            )}
          </ul>
          {(c.searches_added > 0 || c.searches_saved > 0) && (
            <p className={ui.hint}>
              One round of searches:{" "}
              {[
                c.searches_added > 0 && `up to ${formatCount(c.searches_added)} more`,
                c.searches_saved > 0 && `up to ${formatCount(c.searches_saved)} fewer`,
              ]
                .filter(Boolean)
                .join(", ")}
              . Your limits still apply.
            </p>
          )}
          {c.samples.length > 0 && (
            <details>
              <summary>Which ones ({plural(c.samples.length, "example")})</summary>
              <ul className={s.samples}>
                {c.samples.map((x) => (
                  <li key={x.item_id} className={s.sample}>
                    <Link to={`/findings?item=${x.item_id}`} className={s.sampleName}>
                      {itemTitle({
                        media: x.season != null || x.episode_title != null ? "episode" : "movie",
                        title: x.title,
                        season: x.season,
                        episode: x.episode,
                        episode_title: x.episode_title,
                      })}
                    </Link>
                    <span className={s.sampleMeta}>
                      <StatusChip status={x.before} />
                      <span aria-hidden="true">→</span>
                      <span className="visually-hidden">becomes</span>
                      <StatusChip status={x.after} />
                    </span>
                  </li>
                ))}
              </ul>
            </details>
          )}
        </>
      )}
    </section>
  );
}

/** Dry-run of the current definition, debounced so typing does not flood the server. */
export function PreviewPanel({
  def,
  valid,
  targetId,
}: {
  def: TargetDef;
  valid: boolean;
  /** The saved target being edited: the preview then says what saving changes. */
  targetId?: number;
}) {
  const [instanceId, setInstanceId] = useState<number | null>(null);
  const [allSamples, setAllSamples] = useState(false);
  const titleId = useId();
  // The result does not depend on the name (the server only checks that it is well formed), so
  // a fixed one keeps typing a name from re-running the whole library. Validity is debounced
  // with the definition: a definition that was invalid when it settled is never sent.
  const live = valid ? JSON.stringify({ ...def, name: "Preview" }) : null;
  const debounced = useDebounced(live, 400);
  const settled = debounced === live;

  const preview = useQuery({
    queryKey: ["preview", debounced, instanceId, targetId],
    // A superseded preview (the definition changed again) is cancelled, not run to the end.
    queryFn: ({ signal }) =>
      unwrap(
        api.POST("/api/v1/targets/preview", {
          body: {
            definition: JSON.parse(debounced as string) as TargetDef,
            instance_id: instanceId,
            target_id: targetId,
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
  else if (preview.isError) summary = `Preview failed: ${errorMessage(preview.error)}`;
  else if (data && !updating) {
    const violations = data.statuses.find((c) => c.key === "violation")?.count ?? 0;
    summary = `${plural(data.total, "item")} evaluated, ${formatCount(violations)} below target.`;
  }

  return (
    <Card className={s.preview} aria-labelledby={titleId}>
      <div className={ui.cardHeader}>
        <h2 id={titleId} className={s.previewTitle}>
          Live preview
        </h2>
        {updating && <Spinner />}
      </div>
      <p className="visually-hidden" role="status">
        {summary}
      </p>
      <Field label="Evaluate against">
        {(p) => <InstanceSelect {...p} value={instanceId} onChange={setInstanceId} />}
      </Field>

      {/* A scrolling region takes focus, so the keyboard can scroll it too. */}
      <div className={s.previewBody} tabIndex={0} role="region" aria-label="Preview results">
        {!valid && <p className={ui.muted}>Fix the highlighted problems to see the preview.</p>}
        {valid && preview.isError && (
          <p className={ui.errorText}>
            <span>{errorMessage(preview.error)}</span>
            <RequestId error={preview.error} />
          </p>
        )}
        {valid && preview.isPending && !preview.isError && <Skeleton height="8rem" />}
        {valid && data && !preview.isError && (
          <>
            {data.change && data.change.items > 0 && <Change change={data.change} />}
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
              <ul className={s.countList} aria-label="By what is missing">
                {data.kinds.map((c) => (
                  <li key={c.key}>
                    <Chip tone="neutral">{label(KIND_LABEL, c.key)}</Chip>{" "}
                    <span>{formatCount(c.count)}</span>
                  </li>
                ))}
              </ul>
            )}
            {data.subs_unclear > 0 && (
              <p className={ui.muted}>
                {plural(data.subs_unclear, "item")} decided only by unclear subtitle data.
              </p>
            )}
            {data.samples.length > 0 ? (
              <>
                <h3 className={s.sampleTitle}>
                  Sample ({data.samples.length}, below target first)
                </h3>
                <ul className={s.samples}>
                  {(allSamples ? data.samples : data.samples.slice(0, SAMPLE_SHOWN)).map((x) => (
                    <li key={x.item_id} className={s.sample}>
                      <Link to={`/findings?item=${x.item_id}`} className={s.sampleName}>
                        {itemTitle({
                          media: x.season != null || x.episode_title != null ? "episode" : "movie",
                          title: x.title,
                          season: x.season,
                          episode: x.episode,
                          episode_title: x.episode_title,
                        })}
                      </Link>
                      <span className={s.sampleMeta}>
                        <StatusChip status={x.status} />
                        <KindChips status={x.status} kinds={x.kinds} />
                        {x.audio.length > 0 && (
                          <span className={s.langs}>
                            <span className={ui.hint}>Audio</span>
                            {x.audio.map((l) => (
                              <Lang key={l} code={l} />
                            ))}
                          </span>
                        )}
                        {x.subtitles.length > 0 && (
                          <span className={s.langs}>
                            <span className={ui.hint}>Subtitles</span>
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
