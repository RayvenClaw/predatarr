import { useMutation, useQueryClient } from "@tanstack/react-query";
import { api, unwrap } from "../../api/client";
import { keys, type ItemDetail } from "../../api/queries";
import { Alert, Button, ErrorText, RelTime, Spinner, ui } from "../../components/ui";
import { useClock } from "../../lib/clock";
import { formatBytes, formatCount, plural, SYNC_ERROR_LABEL } from "../../lib/format";
import s from "./Findings.module.css";

type Check = ItemDetail["release_check"];
type Last = NonNullable<Check["last"]>;

const CHECK_ERROR: Record<string, string> = {
  ...SYNC_ERROR_LABEL,
  search_cap_reached: "The hourly or daily search limit is used up.",
  nothing_to_fix: "This item has nothing to fix.",
  indexers_unavailable: "No indexer linked to the instance can search right now.",
  no_target: "This item has no target.",
  internal: "The check failed. See the logs.",
};

function Best({ last }: { last: Last }) {
  const best = last.best;
  if (!best) return null;
  return (
    <dl className={s.facts}>
      <dt>{best.rejected ? "Best fix (rejected)" : "Best fix"}</dt>
      <dd className={s.break}>{best.title || "(no title)"}</dd>
      <dt>From</dt>
      <dd>
        {best.indexer ?? "unknown indexer"} · {best.quality}
        {best.languages.length > 0 && ` · ${best.languages.join(", ")}`} · {formatBytes(best.size)}
      </dd>
    </dl>
  );
}

function Result({ last, arr }: { last: Last; arr: string }) {
  const found = plural(last.total, "release");
  switch (last.verdict) {
    case "fixable":
      return (
        <Alert tone="ok" icon="✓">
          <strong>A fix is out there.</strong>
          <span>
            {arr} found {found}; {plural(last.grabbable, "release")} that would fix this item{" "}
            {last.grabbable === 1 ? "is" : "are"} acceptable to {arr}. A search can grab one.
          </span>
        </Alert>
      );
    case "rejected":
      return (
        <Alert tone="warn" icon="!">
          <strong>{arr} rejects every release that would fix this.</strong>
          <span>
            {plural(last.better, "release")} of {formatCount(last.total)} would fix it, but {arr}{" "}
            will not grab {last.better === 1 ? "it" : "them"}. A search will not help until that
            changes.
          </span>
          {last.rejections.length > 0 && (
            <ul className={s.tracks}>
              {last.rejections.map((r) => (
                <li key={r.reason}>
                  {r.reason} <span className={ui.muted}>({formatCount(r.count)}×)</span>
                </li>
              ))}
            </ul>
          )}
        </Alert>
      );
    case "nothing_better":
      return (
        <Alert tone="info" icon="i">
          <strong>Nothing better is out there.</strong>
          <span>
            {arr} found {found}, none of which would improve this item.
          </span>
        </Alert>
      );
    case "no_releases":
      return (
        <Alert tone="info" icon="i">
          <strong>No releases found.</strong>
          <span>{arr} found nothing for this item on its indexers.</span>
        </Alert>
      );
    case "unverifiable":
      return (
        <Alert tone="info" icon="?">
          <strong>Cannot tell.</strong>
          <span>
            {arr} found {found}, but their names do not say what languages they carry, so predatarr
            cannot tell whether one fixes this item.
          </span>
        </Alert>
      );
  }
}

/** Has the *arr grab the release shown as the best fix, while it still remembers what it found. */
function Take({ itemId, until, arr }: { itemId: number; until: number | null; arr: string }) {
  const qc = useQueryClient();
  const now = useClock();
  const take = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/items/{id}/release-check/take", { params: { path: { id: itemId } } }),
      ),
    // Also after a refusal: the release may be off the offer now.
    onSettled: () => void qc.invalidateQueries({ queryKey: keys.item(itemId) }),
  });
  const offered = until != null && until * 1000 > now;
  return (
    <>
      {offered && !take.isSuccess && (
        <div className={ui.actions}>
          <Button
            size="sm"
            variant="primary"
            busy={take.isPending}
            disabled={take.isPending}
            onClick={() => take.mutate()}
          >
            Take this release
          </Button>
          <span className={ui.hint}>{arr} downloads it now. No further search is needed.</span>
        </div>
      )}
      <span className={ui.hint} role="status">
        {take.isSuccess && `${arr} has taken it. The timeline below follows the download.`}
      </span>
      <ErrorText error={take.error} />
    </>
  );
}

/** "Is a fix out there?": a look at the releases the *arr finds. */
export function ReleaseCheck({
  itemId,
  check,
  arr,
  episode = false,
}: {
  itemId: number;
  check: Check;
  arr: string;
  /** The item is an episode: the check searched for it alone, not for its season. */
  episode?: boolean;
}) {
  const qc = useQueryClient();
  const start = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/items/{id}/release-check", {
          params: { path: { id: itemId } },
        }),
      ),
    onSuccess: () => void qc.invalidateQueries({ queryKey: keys.item(itemId) }),
  });
  const running = check.running || start.isPending;
  return (
    <div className={s.check}>
      <div className={ui.actions}>
        <Button size="sm" busy={running} disabled={running} onClick={() => start.mutate()}>
          {check.last ? "Check again" : "Check for releases"}
        </Button>
        {running && (
          <span className={ui.loadingInline} role="status">
            <Spinner /> Asking {arr} to search its indexers. This can take a minute.
          </span>
        )}
      </div>
      <p className={ui.hint}>
        Counts as one search toward your limits. The check itself downloads nothing.
      </p>
      <ErrorText error={start.error} />
      {!running && check.error && (
        <Alert tone="danger" icon="!" role="alert">
          <span>{CHECK_ERROR[check.error] ?? `The check failed (${check.error}).`}</span>
        </Alert>
      )}
      {check.last && (
        <>
          <Result last={check.last} arr={arr} />
          <Best last={check.last} />
          {/* Keyed: what was said about one check's release is not about the next one's. */}
          <Take
            key={check.last.checked_at}
            itemId={itemId}
            until={check.takeable_until ?? null}
            arr={arr}
          />
          {episode && (
            <p className={ui.hint}>
              This looked for this episode alone. A season pack is not covered, so a verdict of
              “nothing out there” does not stop a season search for its season.
            </p>
          )}
          <p className={ui.hint}>
            Checked <RelTime at={check.last.checked_at} />.
            {check.last.current
              ? " Hunts use this result while it is recent."
              : " Out of date: hunts ignore it."}
          </p>
        </>
      )}
    </div>
  );
}
