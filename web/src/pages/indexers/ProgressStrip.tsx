import { useId, useState } from "react";
import { Button, Chip, ui, type Tone } from "../../components/ui";
import { formatCount, formatMs, plural } from "../../lib/format";
import { errorText } from "./RequestsPage";
import type { IndexerProgress, SearchStatus } from "./searchModel";
import s from "./Search.module.css";

/** Why an indexer gave nothing, beyond the request log's codes. */
const SEARCH_ERROR: Record<string, string> = {
  not_supported: "Cannot search this way",
  timeout: "Did not answer in time",
};

export function indexerError(code: string): string {
  return SEARCH_ERROR[code] ?? errorText(code) ?? code;
}

/** What one indexer is doing, in words. */
export function progressText(ix: IndexerProgress): string {
  const releases = plural(ix.releases, "release");
  // A cache-only search reads stored answers, not pages of the indexer.
  const cache = ix.origin === "cache";
  switch (ix.state) {
    case "waiting":
      return "waiting";
    case "running":
      if (cache) return `reading the cache · ${releases} so far`;
      return ix.pages === 0
        ? "asking…"
        : `reading page ${formatCount(ix.pages + 1)} · ${releases} so far`;
    case "skipped":
      return indexerError(ix.error ?? "not_supported");
    case "failed":
      return `stopped: ${indexerError(ix.error ?? "failed")} · ${releases} so far`;
    default:
      return `${releases} · ${plural(ix.pages, cache ? "cached answer" : "page")}`;
  }
}

function tone(ix: IndexerProgress): Tone {
  if (ix.state === "failed") return "danger";
  if (ix.state === "skipped") return "neutral";
  if (ix.state === "done") return ix.releases > 0 ? "ok" : "outline";
  return "info";
}

function headline(status: SearchStatus): string {
  const asked = status.indexers.filter((i) => i.state !== "skipped").length;
  const total = plural(status.total, "release");
  if (status.cache_only) {
    const from = `the cache of ${plural(asked, "indexer")}`;
    return status.state === "running"
      ? `Searching ${from}… ${total} so far`
      : `${total} from ${from}`;
  }
  if (status.state === "running") {
    return `Searching ${plural(asked, "indexer")}… ${total} so far`;
  }
  return `${total} from ${plural(asked, "indexer")}`;
}

/**
 * Why an indexer that found more stopped: Stop leaves it done with `cancelled`. A failed one says
 * why on its chip.
 */
export function stoppedNote(ix: Pick<IndexerProgress, "state" | "error" | "more">): string | null {
  if (!ix.more || ix.state === "failed") return null;
  return ix.error === "cancelled" ? "stopped by you" : "stopped at the search's limit; it has more";
}

/** One chip per indexer with its pages and releases while the search runs, and Stop. */
export function ProgressStrip({
  status,
  onStop,
  stopping,
}: {
  status: SearchStatus;
  onStop: () => void;
  stopping: boolean;
}) {
  const running = status.state === "running";
  const list = useId();
  // A narrow page folds the indexers away (the CSS decides what narrow is): with a dozen of them
  // the list would fill a phone's screen above the first release.
  const [open, setOpen] = useState(false);
  const failed = status.indexers.filter((i) => i.state === "failed").length;
  return (
    <section className={s.progress} aria-label="Search progress">
      <div className={s.progressHead}>
        <p role="status" className={s.progressText}>
          {headline(status)}
        </p>
        <div className={s.progressTools}>
          <Button
            size="sm"
            variant="ghost"
            className={s.indexersToggle}
            aria-expanded={open}
            aria-controls={list}
            onClick={() => setOpen((o) => !o)}
          >
            {failed > 0 ? `Indexers, ${failed} failed` : "Indexers"}
            <span aria-hidden="true">{open ? "▴" : "▾"}</span>
          </Button>
          {running && (
            <Button size="sm" onClick={onStop} busy={stopping}>
              Stop
            </Button>
          )}
        </div>
      </div>
      <ul
        id={list}
        className={s.indexers}
        data-folded={!open || undefined}
        aria-label={status.cache_only ? "Indexers read from the cache" : "Indexers asked"}
      >
        {status.indexers.map((ix) => (
          <li key={ix.id}>
            <Chip tone={tone(ix)} wrap>
              {ix.name}: {progressText(ix)}
            </Chip>
            {stoppedNote(ix) && <span className={ui.hint}> {stoppedNote(ix)}</span>}
            {ix.state === "done" && !ix.more && (
              <span className={ui.hint}>
                {" "}
                {ix.origin === "hit" || ix.origin === "cache" ? "cached" : formatMs(ix.ms)}
              </span>
            )}
          </li>
        ))}
      </ul>
    </section>
  );
}
