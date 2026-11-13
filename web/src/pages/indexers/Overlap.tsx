/**
 * What each indexer alone brought (indexer-proxy spec §8.3.1): the releases the *arr downloaded
 * per indexer, split by whether another indexer offered them too, for the question which account
 * could be cancelled.
 */
import { Card, cx, EmptyState, ErrorState, Skeleton, Table, ui } from "../../components/ui";
import { formatCalendarDate, formatCount, NO_VALUE, plural } from "../../lib/format";
import { useClock } from "../../lib/clock";
import { useIndexerOverlap, type IndexerOverlap } from "./queries";
import s from "./Indexers.module.css";

/** "A", "A and B", "A, B and C". */
function names(list: string[]) {
  if (list.length <= 1) return list.join("");
  return `${list.slice(0, -1).join(", ")} and ${list[list.length - 1]}`;
}

/**
 * What the numbers say, in words: the indexers nothing came from, and those whose every download
 * another indexer had too. Unknown downloads keep an indexer out of the second list.
 */
export function overlapVerdict(list: IndexerOverlap[]): string[] {
  const idle = list.filter((i) => i.enabled && i.grabs === 0).map((i) => i.name);
  const copies = list
    .filter((i) => i.grabs > 0 && i.only_here === 0 && i.unknown === 0)
    .map((i) => i.name);
  const out: string[] = [];
  if (idle.length > 0) out.push(`Nothing was downloaded from ${names(idle)}.`);
  if (copies.length > 0) {
    out.push(`Every release downloaded from ${names(copies)} was on another indexer too.`);
  }
  return out;
}

function withText(i: IndexerOverlap) {
  if (i.with.length === 0) return NO_VALUE;
  return i.with.map((w) => `${w.name ?? "a deleted indexer"} (${formatCount(w.grabs)})`).join(", ");
}

export function Overlap({ days }: { days: number }) {
  const overlap = useIndexerOverlap(days);
  const list = overlap.data?.indexers ?? [];
  const since = overlap.data?.since ?? null;
  // Recording began inside the range: the numbers cover less than the range says.
  const now = useClock() / 1000;
  const short = since !== null && since > now - (days - 1) * 86_400;
  const verdict = overlapVerdict(list);
  return (
    <Card aria-label="What each indexer alone brought">
      <div className={s.stack}>
        <h2 className={cx(ui.cardTitle, ui.flush)}>What each indexer alone brought</h2>
        {overlap.isPending && <Skeleton height="8rem" />}
        {overlap.isError && (
          <ErrorState
            stale={!!overlap.data}
            error={overlap.error}
            onRetry={() => void overlap.refetch()}
          />
        )}
        {overlap.data && since === null && (
          <EmptyState title="No downloads recorded yet">
            Each release Radarr or Sonarr downloads through predatarr is noted here from now on,
            with the other indexers that offered it.
          </EmptyState>
        )}
        {overlap.data && since !== null && (
          <>
            {verdict.length > 0 && <p className={ui.flush}>{verdict.join(" ")}</p>}
            <div className={ui.tableWrap}>
              <Table>
                <caption className="visually-hidden">
                  Downloads per indexer over {plural(days, "day")}, by who else offered them
                </caption>
                <thead>
                  <tr>
                    <th scope="col">Indexer</th>
                    <th scope="col" className={ui.num}>
                      Downloads
                    </th>
                    <th scope="col" className={ui.num}>
                      Only here
                    </th>
                    <th scope="col" className={ui.num}>
                      Also elsewhere
                    </th>
                    <th scope="col" className={ui.num}>
                      Not known
                    </th>
                    <th scope="col" className={ui.num}>
                      Fixes
                    </th>
                    <th scope="col" className={ui.num}>
                      Fixes only here
                    </th>
                    <th scope="col">Also on</th>
                  </tr>
                </thead>
                <tbody>
                  {list.map((i) => (
                    <tr key={i.id}>
                      <th scope="row">{i.name}</th>
                      <td className={ui.num}>{formatCount(i.grabs)}</td>
                      <td className={ui.num}>{formatCount(i.only_here)}</td>
                      <td className={ui.num}>{formatCount(i.elsewhere)}</td>
                      <td className={ui.num}>{formatCount(i.unknown)}</td>
                      <td className={ui.num}>{formatCount(i.fixed)}</td>
                      <td className={ui.num}>{formatCount(i.fixed_only_here)}</td>
                      <td>{withText(i)}</td>
                    </tr>
                  ))}
                </tbody>
              </Table>
            </div>
            <p className={cx(ui.hint, ui.flush)}>
              A download is only here when no other indexer offered a release of that name in the
              answers predatarr still keeps, and not known when no kept answer names it. Fixes are
              downloads of a hunt that fixed their item. An indexer that names releases its own way
              looks like the only one that has them, so read this as a hint, not as proof.{" "}
              {short
                ? `Recorded since ${formatCalendarDate(since)}, so this covers less than ${plural(days, "day")}.`
                : ""}
            </p>
          </>
        )}
      </div>
    </Card>
  );
}
