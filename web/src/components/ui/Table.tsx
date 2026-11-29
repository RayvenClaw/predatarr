import { type TableHTMLAttributes, useLayoutEffect, useRef } from "react";
import { cx } from "./cx";
import s from "../ui.module.css";

/**
 * A header's visible text: a hidden one ("Actions" over a row's buttons) labels nothing. A header
 * shortened to fit its column says the whole name in `data-long`, which a card has room for.
 */
function headerLabel(th: HTMLTableCellElement) {
  if (th.dataset.long) return th.dataset.long;
  const shown = th.cloneNode(true) as HTMLElement;
  for (const hidden of shown.querySelectorAll(".visually-hidden")) hidden.remove();
  return shown.classList.contains("visually-hidden") ? "" : (shown.textContent?.trim() ?? "");
}

/** What fills a cell without any text of its own. */
const SHOWS_WITHOUT_TEXT = "img, svg, canvas, progress, meter, input, select, textarea, button, a";

/**
 * Gives each body cell its column's name, which a phone shows beside the value, and spells out the
 * table's roles: the block layout there would otherwise take them from assistive technology.
 */
export function labelTableCells(table: HTMLTableElement) {
  const headers: string[] = [];
  for (const th of table.tHead?.rows[0]?.cells ?? []) {
    for (let i = 0; i < th.colSpan; i++) headers.push(headerLabel(th as HTMLTableCellElement));
  }
  table.setAttribute("role", "table");
  for (const group of [table.tHead, ...table.tBodies]) group?.setAttribute("role", "rowgroup");
  for (const row of table.rows) {
    row.setAttribute("role", "row");
    let column = 0;
    for (const cell of row.cells) {
      const inHead = row.parentElement === table.tHead;
      const rowHead = !inHead && cell.tagName === "TH";
      cell.setAttribute("role", inHead ? "columnheader" : rowHead ? "rowheader" : "cell");
      const label = inHead || rowHead || cell.colSpan > 1 ? "" : (headers[column] ?? "");
      if (label) cell.setAttribute("data-label", label);
      else cell.removeAttribute("data-label");
      // A phone's card would show the label with nothing beside it.
      cell.toggleAttribute(
        "data-empty",
        label !== "" && !cell.textContent?.trim() && !cell.querySelector(SHOWS_WITHOUT_TEXT),
      );
      column += cell.colSpan;
    }
  }
}

/** The shared table: on a phone each row becomes a card of label and value, not a sideways scroll. */
export function Table({ className, ...rest }: TableHTMLAttributes<HTMLTableElement>) {
  const ref = useRef<HTMLTableElement>(null);
  useLayoutEffect(() => {
    const table = ref.current;
    if (!table) return;
    labelTableCells(table);
    // A row can arrive from a component below this one, which re-renders on its own.
    const rows = new MutationObserver(() => labelTableCells(table));
    rows.observe(table, { childList: true, subtree: true });
    return () => rows.disconnect();
  }, []);
  return <table ref={ref} className={cx(s.table, s.tableCards, className)} {...rest} />;
}

/**
 * Ref for a row that scrolls sideways (a tab strip): keeps `data-more` on it at `start`, `end` or
 * `both`, the sides with more out of view, which fade there (styles.css), so a strip cut at the
 * edge reads as "scroll" instead of a label cut in half.
 */
export function trackScrollCue(row: HTMLElement | null) {
  if (!row) return;
  const update = () => {
    const start = row.scrollLeft > 1;
    const end = row.scrollLeft + row.clientWidth < row.scrollWidth - 1;
    const more = start && end ? "both" : start ? "start" : end ? "end" : "";
    if (more) row.dataset.more = more;
    else delete row.dataset.more;
  };
  update();
  const observer = new ResizeObserver(update);
  observer.observe(row);
  row.addEventListener("scroll", update, { passive: true });
  return () => {
    observer.disconnect();
    row.removeEventListener("scroll", update);
    delete row.dataset.more;
  };
}

/**
 * Ref for a save bar that sticks to the bottom of the screen: keeps `--save-bar-h` on the bar's
 * parent at the bar's height, which the parent's other controls keep clear when focus scrolls
 * them into view (scroll-margin-bottom in the page's stylesheet). The bar wraps to two rows on a
 * phone and grows with a failed save's message. Hidden with its tab, it has no height and leaves
 * the stylesheet's one-row default.
 */
export function trackSaveBarHeight(bar: HTMLElement | null) {
  const parent = bar?.parentElement;
  if (!bar || !parent) return;
  const observer = new ResizeObserver((entries) => {
    const height = entries[0]?.borderBoxSize[0]?.blockSize ?? 0;
    if (height > 0) parent.style.setProperty("--save-bar-h", `${height}px`);
    else parent.style.removeProperty("--save-bar-h");
  });
  observer.observe(bar, { box: "border-box" });
  return () => {
    observer.disconnect();
    parent.style.removeProperty("--save-bar-h");
  };
}
