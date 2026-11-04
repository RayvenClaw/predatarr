/** The "Continue watching" row of the NZB library page (spec streaming.md §35). */
import { Link } from "react-router";
import { PosterThumb, posterUrl } from "./Poster";
import type { NzbEntry } from "./model";
import s from "./NzbLibrary.module.css";
import { shelf, where, type EntryProgress } from "./progress";

export function ContinueWatching({
  entries,
  progress,
}: {
  entries: readonly NzbEntry[];
  progress: readonly EntryProgress[];
}) {
  const byId = new Map(entries.map((e) => [e.id, e]));
  const items = shelf(progress).flatMap((p) => {
    const entry = byId.get(p.library_id);
    return entry ? [{ entry, p }] : [];
  });
  if (items.length === 0) return null;
  return (
    <section className={s.shelf} aria-label="Continue watching">
      <h2 className={s.sideTitle}>Continue watching</h2>
      <ul className={s.shelfList}>
        {items.map(({ entry, p }) => (
          <li key={entry.id}>
            <Link to={`/watch/library/${entry.id}`} className={s.shelfItem}>
              <PosterThumb src={posterUrl(entry)} />
              <span className={s.shelfName}>{entry.name}</span>
              <span className={s.where}>{where(p)}</span>
              {p.duration > 0 && (
                <progress
                  className={s.shelfBar}
                  max={p.duration}
                  value={Math.min(p.seconds, p.duration)}
                  aria-label="Watched so far"
                />
              )}
            </Link>
          </li>
        ))}
      </ul>
    </section>
  );
}
