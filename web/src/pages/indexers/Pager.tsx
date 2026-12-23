import { Button, Select, ui } from "../../components/ui";
import { formatCount } from "../../lib/format";
import { PAGE_SIZES } from "./searchModel";
import s from "./Search.module.css";

/** "1–50 of 1,204 (3,810 in this search)". */
export function rangeText(offset: number, shown: number, matched: number, total: number): string {
  if (matched === 0) return "No releases";
  const range = `${formatCount(offset + 1)}–${formatCount(offset + shown)} of ${formatCount(matched)}`;
  return matched === total ? range : `${range} (${formatCount(total)} in this search)`;
}

/** The page size, the way around the pages and where the rows are. */
export function Pager({
  offset,
  limit,
  shown,
  matched,
  total,
  onOffset,
  onLimit,
  compact = false,
}: {
  offset: number;
  limit: number;
  /** Rows on this page. */
  shown: number;
  matched: number;
  total: number;
  onOffset: (offset: number) => void;
  onLimit: (limit: number) => void;
  /** The bar under the table: only the way around the pages. */
  compact?: boolean;
}) {
  const pages = Math.max(1, Math.ceil(matched / limit));
  const page = Math.min(pages, Math.floor(offset / limit) + 1);
  const last = (pages - 1) * limit;
  return (
    <nav
      className={compact ? s.pagerEnd : s.pager}
      aria-label={compact ? "More pages of results" : "Pages of results"}
    >
      {!compact && (
        <>
          <span className={s.range} aria-live="polite">
            {rangeText(offset, shown, matched, total)}
          </span>
          <label className={ui.inline}>
            <span>Rows per page</span>
            <Select value={limit} onChange={(e) => onLimit(Number(e.target.value))}>
              {PAGE_SIZES.map((n) => (
                <option key={n} value={n}>
                  {n}
                </option>
              ))}
            </Select>
          </label>
        </>
      )}
      <div className={s.pageButtons}>
        <Button size="sm" aria-label="First page" disabled={page <= 1} onClick={() => onOffset(0)}>
          «
        </Button>
        <Button
          size="sm"
          aria-label="Previous page"
          disabled={page <= 1}
          onClick={() => onOffset(Math.max(0, offset - limit))}
        >
          ‹
        </Button>
        <span className={s.pageNumber}>
          Page {formatCount(page)} of {formatCount(pages)}
        </span>
        <Button
          size="sm"
          aria-label="Next page"
          disabled={page >= pages}
          onClick={() => onOffset(offset + limit)}
        >
          ›
        </Button>
        <Button
          size="sm"
          aria-label="Last page"
          disabled={page >= pages}
          onClick={() => onOffset(last)}
        >
          »
        </Button>
      </div>
    </nav>
  );
}
