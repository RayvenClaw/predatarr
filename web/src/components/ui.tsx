import {
  cloneElement,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ButtonHTMLAttributes,
  type HTMLAttributes,
  type MouseEvent,
  type ReactElement,
  type ReactNode,
  type Ref,
  type SelectHTMLAttributes,
  type TableHTMLAttributes,
} from "react";
import { createPortal } from "react-dom";
import { Link, useHref, useLocation, useNavigate } from "react-router";
import { ApiError, errorMessage } from "../api/client";
import { useClock } from "../lib/clock";
import { formatCount, formatDateTime, formatRelative } from "../lib/format";
import { guarding, LEAVE_MESSAGE, noteEntry, setLeavePrompt, useDirtyGuard } from "../lib/hooks";
import s from "./ui.module.css";

export { s as ui };

export const cx = (...names: (string | false | null | undefined)[]) =>
  names.filter(Boolean).join(" ");

type Variant = "primary" | "secondary" | "danger" | "ghost";

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: Variant;
  size?: "sm" | "md";
  icon?: boolean;
  busy?: boolean;
  /**
   * Disabled only for ARIA and clicks: a button that disables itself while focused, as Save does
   * when saved, would drop the keyboard's place.
   */
  keepFocus?: boolean;
  ref?: Ref<HTMLButtonElement>;
}

export function buttonClass(variant: Variant = "secondary", size: "sm" | "md" = "md") {
  return cx(
    s.button,
    variant === "primary" && s.primary,
    variant === "danger" && s.danger,
    variant === "ghost" && s.ghost,
    size === "sm" && s.sm,
  );
}

/**
 * A button. While `busy` it shows a spinner and ignores clicks (and so does not submit its form),
 * but stays focusable, even if the caller also passes `disabled` for the same pending action: a
 * disabled button would drop keyboard focus to <body> mid-action.
 */
export function Button({
  variant = "secondary",
  size = "md",
  icon = false,
  busy = false,
  className,
  children,
  disabled,
  keepFocus,
  type = "button",
  onClick,
  ...rest
}: ButtonProps) {
  const inert = busy || (keepFocus && disabled);
  return (
    <button
      type={type}
      className={cx(buttonClass(variant, size), icon && s.iconButton, className)}
      disabled={disabled && !busy && !keepFocus}
      aria-disabled={inert || undefined}
      aria-busy={busy || undefined}
      {...rest}
      onClick={inert ? (e) => e.preventDefault() : onClick}
    >
      {busy && <span className={s.spinner} aria-hidden="true" />}
      {children}
    </button>
  );
}

export type Tone = "ok" | "warn" | "danger" | "neutral" | "info" | "outline";

/** A status chip. Always text, optionally with a glyph, so colour is never the only signal. */
export function Chip({
  tone = "neutral",
  icon,
  children,
  title,
  wrap = false,
}: {
  tone?: Tone;
  icon?: string;
  children: ReactNode;
  title?: string;
  /** A sentence, not a word or two: it may wrap inside its container instead of overflowing. */
  wrap?: boolean;
}) {
  return (
    <span className={cx(s.chip, s[`tone-${tone}`], wrap && s.chipWrap)} title={title}>
      {icon && (
        <span className={s.chipIcon} aria-hidden="true">
          {icon}
        </span>
      )}
      {children}
    </span>
  );
}

/**
 * A count on a filter button. Assistive tech hears it after the label as "Status, 2 selected"
 * rather than run into it ("Status2").
 */
export function Badge({ count, label = "selected" }: { count: number; label?: string }) {
  const n = formatCount(count);
  return (
    <span className={s.badge}>
      <span aria-hidden="true">{n}</span>
      <span className="visually-hidden">{`, ${n} ${label}`}</span>
    </span>
  );
}

/**
 * "3 hours ago" that also gives the exact time: as a tooltip, to screen readers after the
 * relative text (a tooltip reaches neither them nor touch), and machine-readable in dateTime.
 * Without a time it says `empty`. `upcoming` marks a time still to come, such as the next sync.
 */
export function RelTime({
  at,
  empty = "never",
  upcoming = false,
}: {
  at: number | null | undefined;
  empty?: string;
  upcoming?: boolean;
}) {
  const now = useClock() / 1000;
  if (!at) return <>{empty}</>;
  const when = new Date(at * 1000);
  // Past what a Date holds (the "forever" sentinel) there is no exact time to give.
  if (Number.isNaN(when.getTime())) return <>{formatRelative(at, now, upcoming)}</>;
  const exact = formatDateTime(at);
  return (
    <time className={s.relTime} dateTime={when.toISOString()} title={exact}>
      {formatRelative(at, now, upcoming)}
      <span className="visually-hidden"> ({exact})</span>
    </time>
  );
}

export function Lang({ code, title }: { code: string; title?: string }) {
  return (
    <span className={s.lang} title={title}>
      {code}
    </span>
  );
}

export function Card({
  children,
  className,
  ...rest
}: { children: ReactNode; className?: string } & HTMLAttributes<HTMLElement>) {
  return (
    <section className={cx(s.card, className)} {...rest}>
      {children}
    </section>
  );
}

/** A header's visible text: a hidden one ("Actions" over a row's buttons) labels nothing. */
function headerLabel(th: HTMLTableCellElement) {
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

/** The browser tab names the page, so several open tabs and the history can be told apart. */
export function useDocumentTitle(title: string | undefined) {
  useEffect(() => {
    if (title) document.title = `${title} · predatarr`;
  }, [title]);
}

/** A page above the current one in the breadcrumb trail. */
export interface Crumb {
  label: string;
  to: string;
}

/** Where the page sits: its parent pages as links, ending with the page itself. */
function Breadcrumbs({ crumbs, current }: { crumbs: Crumb[]; current: ReactNode }) {
  return (
    <nav aria-label="Breadcrumb" className={s.crumbs}>
      <ol>
        {crumbs.map((c) => (
          <li key={c.to}>
            <Link to={c.to}>{c.label}</Link>
            <span className={s.crumbSep} aria-hidden="true">
              /
            </span>
          </li>
        ))}
        <li>
          <span aria-current="page" className={s.crumbCurrent}>
            {current}
          </span>
        </li>
      </ol>
    </nav>
  );
}

export function PageHeader({
  title,
  description,
  actions,
  crumbs,
  help,
  documentTitle,
}: {
  title: ReactNode;
  /** The tab's title and so the browser history's, when it should differ from `title`. */
  documentTitle?: string;
  description?: ReactNode;
  actions?: ReactNode;
  /** The pages above this one, outermost first. Top-level pages have none. */
  crumbs?: Crumb[];
  /** How the page works, in a few points: see PageHelp. */
  help?: { id: string; content: ReactNode };
}) {
  useDocumentTitle(documentTitle ?? (typeof title === "string" ? title : undefined));
  return (
    <>
      <header className={s.pageHeader}>
        <div>
          {crumbs && crumbs.length > 0 && <Breadcrumbs crumbs={crumbs} current={title} />}
          <h1>{title}</h1>
          {description && <p>{description}</p>}
        </div>
        {actions && <div className={s.actions}>{actions}</div>}
      </header>
      {help && <PageHelp id={help.id}>{help.content}</PageHelp>}
    </>
  );
}

const HELP_KEY = "predatarr.help.folded";

function foldedHelp(): string[] {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(HELP_KEY) ?? "[]");
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];
  } catch {
    return [];
  }
}

function rememberHelp(id: string, open: boolean) {
  const rest = foldedHelp().filter((x) => x !== id);
  try {
    localStorage.setItem(HELP_KEY, JSON.stringify(open ? rest : [...rest, id]));
  } catch {
    // Blocked storage: the help just opens again next time.
  }
}

/**
 * A page's "How this page works", open on a first visit so the page explains itself, and folded
 * for good once the user folds it (per page, in this browser).
 */
export function PageHelp({ id, children }: { id: string; children: ReactNode }) {
  const [open, setOpen] = useState(() => !foldedHelp().includes(id));
  return (
    <details
      className={s.help}
      open={open}
      onToggle={(e) => {
        const now = e.currentTarget.open;
        if (now === open) return;
        setOpen(now);
        rememberHelp(id, now);
      }}
    >
      <summary className={s.helpSummary}>
        <span className={s.helpIcon} aria-hidden="true">
          ?
        </span>
        How this page works
      </summary>
      {/* Only while open: a folded panel costs the page nothing. */}
      {open && <div className={s.helpBody}>{children}</div>}
    </details>
  );
}

/** Terms and what they mean, for a PageHelp: each term bold, its meaning beside it. */
export function HelpTerms({ terms }: { terms: [ReactNode, ReactNode][] }) {
  return (
    <dl className={s.helpTerms}>
      {terms.map(([term, text], i) => (
        <div key={i}>
          <dt>{term}</dt>
          <dd>{text}</dd>
        </div>
      ))}
    </dl>
  );
}

export function Spinner({ large = false, label }: { large?: boolean; label?: string }) {
  return (
    <span
      className={cx(s.spinner, large && s.spinnerLg)}
      role={label ? "status" : undefined}
      aria-label={label}
      aria-hidden={label ? undefined : true}
    />
  );
}

/** How long a new loading status stays empty before it says what loads. */
const ANNOUNCE_AFTER_MS = 100;

/**
 * `text`, but only from a moment after mount. Screen readers announce changes to a live region,
 * not what it holds when it is inserted, so a status that mounts with its message often stays
 * silent; and a load done sooner than this is not worth announcing.
 */
export function useLateText(text: string) {
  const [shown, setShown] = useState("");
  useEffect(() => {
    const timer = setTimeout(() => setShown(text), ANNOUNCE_AFTER_MS);
    return () => clearTimeout(timer);
  }, [text]);
  return shown;
}

/**
 * A spinner and its words. `inline` is for one inside a card after other content: small and
 * at the content's start edge, where the page-sized centred one left a wide empty block.
 */
export function Loading({
  label = "Loading…",
  inline = false,
}: {
  label?: string;
  inline?: boolean;
}) {
  const said = useLateText(label);
  return (
    <div className={inline ? s.loadingInline : s.center}>
      <Spinner large={!inline} />
      {/* Seen at once; heard from the status beside it once that is in place. */}
      <span aria-hidden="true">{label}</span>
      <span className="visually-hidden" role="status">
        {said}
      </span>
    </div>
  );
}

export function Skeleton({ height = "1rem", width = "100%" }: { height?: string; width?: string }) {
  return <span className={s.skeleton} style={{ height, width }} aria-hidden="true" />;
}

/**
 * Placeholder shapes while something first loads. Screen readers hear `label`, as they hear
 * Loading's text, once the status is in place; the shapes are hidden from them. No aria-busy:
 * on a live region it lets them hold back the very announcement this exists for.
 */
export function Skeletons({
  label = "Loading…",
  className,
  children,
}: {
  label?: string;
  className?: string;
  children: ReactNode;
}) {
  const said = useLateText(label);
  return (
    <div className={className} role="status">
      <span className="visually-hidden">{said}</span>
      {children}
    </div>
  );
}

export function RequestId({ error }: { error: unknown }) {
  if (!(error instanceof ApiError) || !error.requestId) return null;
  return <span className={s.requestId}>Request ID: {error.requestId}</span>;
}

/** A recoverable failure with the server's message, request id and a retry button. */
export function ErrorState({
  error,
  onRetry,
  title = "Could not load this",
  stale = false,
}: {
  error: unknown;
  onRetry?: () => void;
  title?: string;
  /**
   * What loaded before is still on screen, and only a refresh (a poll, a live update) failed: a
   * line above it says so, instead of a block that pushes the data down at every network blip.
   */
  stale?: boolean;
}) {
  if (stale) {
    return (
      <div className={s.refreshFailed}>
        <ErrorText error={error} />
        {onRetry && (
          <Button size="sm" onClick={onRetry}>
            Retry
          </Button>
        )}
      </div>
    );
  }
  return (
    <div className={s.state} role="alert">
      <span className={s.stateTitle}>{title}</span>
      <span>{errorMessage(error)}</span>
      <RequestId error={error} />
      {onRetry && <Button onClick={onRetry}>Retry</Button>}
    </div>
  );
}

/**
 * Inline error under a form or action: the server's message and request id. Anything else (a
 * bug in the page, not a server answer) gets a generic message, as in ErrorState.
 */
export function ErrorText({ error }: { error: unknown }) {
  if (!error) return null;
  return (
    <p className={s.errorText} role="alert">
      <span>{errorMessage(error)}</span>
      <RequestId error={error} />
    </p>
  );
}

export function EmptyState({
  title,
  children,
  action,
}: {
  title: string;
  children?: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className={s.state}>
      <span className={s.stateTitle}>{title}</span>
      {children && <span>{children}</span>}
      {action}
    </div>
  );
}

/** A filtered list came back empty: the same words everywhere, and the way out beside them. */
export function NoMatches({
  onClear,
  children = "Try another search or clear the filters.",
}: {
  onClear: () => void;
  children?: ReactNode;
}) {
  return (
    <EmptyState title="Nothing matches" action={<Button onClick={onClear}>Clear filters</Button>}>
      {children}
    </EmptyState>
  );
}

export function Alert({
  tone = "warn",
  icon = "!",
  children,
  role,
}: {
  tone?: "warn" | "danger" | "info" | "ok";
  icon?: string;
  children: ReactNode;
  role?: "alert" | "status";
}) {
  return (
    <div className={cx(s.alert, s[`tone-${tone}`])} role={role}>
      <span aria-hidden="true">{icon}</span>
      <div className={s.alertBody}>{children}</div>
    </div>
  );
}

export interface FieldControlProps {
  id: string;
  "aria-describedby"?: string;
  "aria-invalid"?: boolean;
}

/** Label + control + hint + error, wired with ids for assistive tech. */
export function Field({
  label,
  hint,
  error,
  children,
}: {
  label: ReactNode;
  hint?: ReactNode;
  error?: ReactNode;
  children: (props: FieldControlProps) => ReactNode;
}) {
  const id = useId();
  const hintId = `${id}-hint`;
  const errId = `${id}-err`;
  const describedBy = [hint ? hintId : null, error ? errId : null].filter(Boolean).join(" ");
  return (
    <div className={s.field}>
      <label className={s.label} htmlFor={id}>
        {label}
      </label>
      {children({
        id,
        "aria-describedby": describedBy || undefined,
        "aria-invalid": error ? true : undefined,
      })}
      {hint && (
        <span id={hintId} className={s.hint}>
          {hint}
        </span>
      )}
      {error && (
        <span id={errId} className={s.fieldError}>
          {error}
        </span>
      )}
    </div>
  );
}

export function Select({
  className,
  ...rest
}: SelectHTMLAttributes<HTMLSelectElement> & { ref?: Ref<HTMLSelectElement> }) {
  return <select className={cx(s.select, className)} {...rest} />;
}

export function Checkbox({
  label,
  hint,
  checked,
  onChange,
  disabled,
  describedBy,
}: {
  label: ReactNode;
  hint?: ReactNode;
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
  /** Ids of text elsewhere that also describes it, heard after its hint: a warning, an error. */
  describedBy?: string;
}) {
  const id = useId();
  const described = [hint ? `${id}-hint` : null, describedBy].filter(Boolean).join(" ");
  return (
    <div className={s.field}>
      <label className={s.check} htmlFor={id}>
        <input
          id={id}
          type="checkbox"
          checked={checked}
          disabled={disabled}
          aria-describedby={described || undefined}
          onChange={(e) => onChange(e.target.checked)}
        />
        <span>{label}</span>
      </label>
      {hint && (
        <span id={`${id}-hint`} className={s.hint}>
          {hint}
        </span>
      )}
    </div>
  );
}

/** What can take focus with a click or Tab. */
const FOCUSABLE =
  'button:not(:disabled), input:not(:disabled):not([type="hidden"]), select:not(:disabled), textarea:not(:disabled), a[href], [tabindex]:not([tabindex="-1"])';

/** True when a click on a `<dialog>` landed on its backdrop rather than on the dialog. */
function onBackdrop(e: MouseEvent<HTMLDialogElement>) {
  if (e.target !== e.currentTarget) return false;
  const r = e.currentTarget.getBoundingClientRect();
  return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
}

/**
 * A modal `<dialog>`, mounted while open. The browser keeps focus inside it, makes the page
 * behind it inert and asks to close it on Escape; a click on the backdrop asks too unless
 * `dismissable` is false. It opens with focus on the element marked `data-autofocus`, else on
 * the first focusable one. Closing puts focus back on what opened it while that can take it.
 * Otherwise focus stays where the page put it meanwhile (a result, or the new page after a link
 * in the dialog), and goes to the page itself (or into a dialog still open beneath this one) only
 * when it went down with the dialog. A dialog held in the query string (a drawer's `?item=`, an
 * editor's `?edit=1`) changes only that on closing, so it returns to its opener.
 */
export function Dialog({
  onClose,
  onClosed,
  dismissable = true,
  guarded = false,
  children,
  ...rest
}: {
  /** Asked to close (Escape, or the backdrop); the owner may refuse by keeping it mounted. */
  onClose: () => void;
  /**
   * The browser closed it regardless, on a close request that came past the Escape handled here
   * (a phone's Back, or Escape with focus outside it). The owner must unmount it. Defaults to
   * `onClose`.
   */
  onClosed?: () => void;
  dismissable?: boolean;
  /**
   * Closing would lose unsaved input: when the browser closes it regardless (a phone's Back), it
   * opens again at once and asks through `onClose`.
   */
  guarded?: boolean;
  children: ReactNode;
} & HTMLAttributes<HTMLDialogElement>) {
  const ref = useRef<HTMLDialogElement>(null);
  const pressed = useRef(false);
  // Read by the browser's close event, which outlives any one render.
  const latest = useRef({ onClose, onClosed, guarded });
  useLayoutEffect(() => {
    latest.current = { onClose, onClosed, guarded };
  });
  // The owner was already told this close happened (a close request that could not be refused).
  const told = useRef(false);

  useLayoutEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    const opener = document.activeElement;
    // The path alone: the query string also changes when such a dialog closes, or as its filters
    // apply, and the user is still on the page that opened it.
    const page = () => window.location.pathname;
    const from = page();
    dialog.showModal();
    // showModal focuses the first focusable element, which in a Modal is its ✕.
    dialog.querySelector<HTMLElement>("[data-autofocus]")?.focus();
    let unmounting = false;
    const onNativeClose = () => {
      if (unmounting || told.current) return;
      const now = latest.current;
      if (now.guarded) {
        dialog.showModal();
        now.onClose();
      } else (now.onClosed ?? now.onClose)();
    };
    dialog.addEventListener("close", onNativeClose);
    return () => {
      unmounting = true;
      dialog.removeEventListener("close", onNativeClose);
      dialog.close();
      // Once this commit is done: what it removed may have been the opener (a revoked key's
      // row), or disabled it (a decision made), and the page may have moved focus itself. After
      // a link in it (the nav drawer, Go to) the user is on a new page, which takes focus.
      setTimeout(() => {
        const at = document.activeElement;
        // Nothing holds focus: it went down with the dialog, or dropped to <body>.
        const lost = !at || at === document.body || dialog.contains(at);
        // <body> is no opener: nothing had focus, as when the dialog opened with the page the
        // user arrived on (a link to /findings?item=N, which went with the page it was on).
        if (
          page() === from &&
          opener instanceof HTMLElement &&
          opener !== document.body &&
          opener.isConnected &&
          !opener.matches(":disabled")
        ) {
          opener.focus();
          if (document.activeElement === opener) return;
        }
        if (!lost) return;
        // A dialog still open beneath this one (a Confirm in a Modal) keeps the page inert, so
        // focus goes back into that dialog: its first field, else its first control.
        const beneath = [...document.querySelectorAll<HTMLDialogElement>("dialog[open]")].at(-1);
        const target = beneath
          ? (beneath.querySelector<HTMLElement>("[data-autofocus]") ??
            beneath.querySelector<HTMLElement>(FOCUSABLE))
          : document.getElementById("main");
        target?.focus();
      });
    };
  }, []);

  // Events from a nested dialog bubble through the React tree; each one acts on its own only.
  return createPortal(
    <dialog
      ref={ref}
      {...rest}
      onCancel={(e) => {
        if (e.target !== e.currentTarget) return;
        // The browser closes it whatever is said here; a guarded one opens again on its close.
        if (!e.cancelable) {
          if (guarded) return;
          told.current = true;
          return (onClosed ?? onClose)();
        }
        e.preventDefault();
        onClose();
      }}
      // Before the browser's own close request: Chrome lets a page refuse only one of those per
      // click, and then closes the dialog whatever its guards say.
      onKeyDown={(e) => {
        if (e.key !== "Escape" || e.defaultPrevented) return;
        if (!e.currentTarget.contains(e.target as Node)) return;
        e.preventDefault();
        onClose();
      }}
      onPointerDown={(e) => {
        pressed.current = dismissable && onBackdrop(e);
      }}
      onClick={(e) => {
        if (pressed.current && onBackdrop(e)) onClose();
        pressed.current = false;
      }}
    >
      {children}
    </dialog>,
    document.body,
  );
}

const DISCARD_MESSAGE = "Close without saving? Your changes will be lost.";

/**
 * Asks in the app's own dialog before a navigation drops unsaved changes (useLeaveGuard, a dirty
 * Modal): a link to another page, Back or Forward (installBackGuard), a jump (leaveThen). Without
 * a data router, whose code would weigh 18 kB on every first load for this alone.
 */
export function LeavePrompt() {
  const navigate = useNavigate();
  const location = useLocation();
  // This page's path as links spell it, base path included.
  const here = useHref(location.pathname);
  const [pending, setPending] = useState<(() => void) | null>(null);
  useEffect(() => noteEntry(), [location.key]);

  useEffect(() => {
    const onClick = (e: globalThis.MouseEvent) => {
      if (!guarding() || e.defaultPrevented) return;
      if (e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
      const a = e.target instanceof Element ? e.target.closest("a[href]") : null;
      if (!(a instanceof HTMLAnchorElement) || a.target === "_blank" || a.hasAttribute("download"))
        return;
      // A fragment (the skip link) stays in this document; its pathname says otherwise, as
      // <base href> resolves "#main" against the app's root.
      if (a.getAttribute("href")?.startsWith("#")) return;
      // Another site opens elsewhere; the same page (a tab, a dialog) keeps the form.
      if (a.origin !== window.location.origin || a.pathname === here) return;
      e.preventDefault();
      e.stopPropagation();
      const to = new URL(a.href);
      const base = new URL(document.baseURI).pathname.replace(/\/$/, "");
      const path = to.pathname.startsWith(base)
        ? to.pathname.slice(base.length) || "/"
        : to.pathname;
      setPending(() => () => void navigate(path + to.search + to.hash));
    };
    // Capture: before the router's own click handler. Back is held by installBackGuard.
    document.addEventListener("click", onClick, true);
    setLeavePrompt((go) => setPending(() => go));
    return () => {
      document.removeEventListener("click", onClick, true);
      setLeavePrompt(null);
    };
  }, [here, navigate]);

  const id = useId();
  if (!pending) return null;
  return (
    <Dialog
      role="alertdialog"
      dismissable={false}
      onClose={() => setPending(null)}
      className={s.dialog}
      aria-labelledby={`${id}-title`}
    >
      <h2 id={`${id}-title`}>{LEAVE_MESSAGE}</h2>
      <div className={s.dialogFooter}>
        <Button onClick={() => setPending(null)}>Stay</Button>
        <Button
          variant="danger"
          onClick={() => {
            setPending(null);
            pending();
          }}
        >
          Leave
        </Button>
      </div>
    </Dialog>
  );
}

/** Modal dialog with a title, optional description and footer. */
/**
 * A question before input is thrown away, in the app's own dialog rather than the browser's,
 * which ignores the theme. `ask` takes what to do on yes; render `question` in the dialog it
 * guards, which stays open beneath it.
 */
export function useDiscardQuestion(message: string, discardLabel = "Discard") {
  const [discard, setDiscard] = useState<(() => void) | null>(null);
  const id = useId();
  const question = discard && (
    <Dialog
      role="alertdialog"
      dismissable={false}
      onClose={() => setDiscard(null)}
      className={s.dialog}
      aria-labelledby={`${id}-title`}
    >
      <h2 id={`${id}-title`}>{message}</h2>
      <div className={s.dialogFooter}>
        <Button onClick={() => setDiscard(null)}>Keep editing</Button>
        <Button
          variant="danger"
          onClick={() => {
            setDiscard(null);
            discard();
          }}
        >
          {discardLabel}
        </Button>
      </div>
    </Dialog>
  );
  return { ask: (then: () => void) => setDiscard(() => then), question };
}

export function Modal({
  open,
  onOpenChange,
  title,
  description,
  children,
  footer,
  wide = false,
  dismissable = true,
  dirty = false,
  discardQuestion = DISCARD_MESSAGE,
  discardLabel,
  busy = false,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: ReactNode;
  description?: ReactNode;
  children?: ReactNode;
  footer?: ReactNode;
  wide?: boolean;
  /** False: a click beside it (on the backdrop) does nothing. Escape and ✕ still close it. */
  dismissable?: boolean;
  /** It holds unsaved input: the backdrop does nothing and Escape or ✕ ask before discarding. */
  dirty?: boolean;
  /** What `dirty` asks, and the button that says yes, for what is lost is no unsaved input. */
  discardQuestion?: string;
  discardLabel?: string;
  /**
   * Its action runs (a save): Escape, ✕ and the backdrop do nothing, as in Confirm, since closing
   * could not stop it. A footer's own Cancel should be disabled meanwhile.
   */
  busy?: boolean;
}) {
  const id = useId();
  // Navigating away (the quick-jump palette) would drop it with the page: ask first there too.
  useDirtyGuard(open && dirty);
  const discard = useDiscardQuestion(discardQuestion, discardLabel);
  if (!open) return null;
  const requestClose = () => {
    if (busy) return;
    if (dirty) discard.ask(() => onOpenChange(false));
    else onOpenChange(false);
  };
  return (
    <Dialog
      onClose={requestClose}
      onClosed={() => onOpenChange(false)}
      dismissable={dismissable && !dirty && !busy}
      // Unsaved input only: while a save runs the browser's close is followed and the result is
      // reported where the dialog was opened.
      guarded={dirty && !busy}
      className={cx(s.dialog, wide && s.dialogWide)}
      aria-labelledby={`${id}-title`}
      aria-describedby={description ? `${id}-desc` : undefined}
    >
      <div className={s.dialogHeader}>
        <div>
          <h2 id={`${id}-title`}>{title}</h2>
          {description && (
            <p id={`${id}-desc`} className={s.dialogDescription}>
              {description}
            </p>
          )}
        </div>
        <Button
          variant="ghost"
          icon
          size="sm"
          aria-label="Close"
          disabled={busy}
          onClick={requestClose}
        >
          ✕
        </Button>
      </div>
      {children}
      {footer && <div className={s.dialogFooter}>{footer}</div>}
      {discard.question}
    </Dialog>
  );
}

/**
 * Confirmation of a consequential action, destructive unless `confirmVariant` says otherwise.
 * `onConfirm` may throw; the error stays in the dialog. While it runs, Cancel and Escape do
 * nothing, since they could not undo it. The wording follows the props while the dialog is open;
 * a caller whose action may change under it records what was offered in `onOpen` and words the
 * dialog from that.
 */
export function Confirm({
  trigger,
  title,
  description,
  confirmLabel,
  confirmVariant = "danger",
  onOpen,
  onConfirm,
  shown = false,
  onHide,
}: {
  /** The button that opens it; it gets an `onClick`. Without one, `shown` opens it. */
  trigger?: ReactElement<{ onClick?: () => void }>;
  /** For an action chosen elsewhere (a menu item): whether it shows, and what closing calls. */
  shown?: boolean;
  onHide?: () => void;
  title: string;
  description: ReactNode;
  confirmLabel: string;
  /** "primary" for an action that destroys nothing, e.g. undoing a block. */
  confirmVariant?: "danger" | "primary";
  /** Called as the trigger opens the dialog. */
  onOpen?: () => void;
  onConfirm: () => Promise<unknown>;
}) {
  const [own, setOwn] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const id = useId();
  const open = trigger ? own : shown;
  const setOpen = (to: boolean) => {
    if (trigger) setOwn(to);
    else if (!to) {
      setError(null);
      onHide?.();
    }
  };
  return (
    <>
      {trigger &&
        cloneElement(trigger, {
          onClick: () => {
            onOpen?.();
            setError(null);
            setOpen(true);
          },
        })}
      {open && (
        <Dialog
          role="alertdialog"
          dismissable={false}
          onClose={() => {
            if (!busy) setOpen(false);
          }}
          onClosed={() => setOpen(false)}
          className={s.dialog}
          aria-labelledby={`${id}-title`}
          aria-describedby={`${id}-desc`}
        >
          <div>
            <h2 id={`${id}-title`}>{title}</h2>
            <p id={`${id}-desc`} className={s.dialogDescription}>
              {description}
            </p>
          </div>
          <ErrorText error={error} />
          <div className={s.dialogFooter}>
            <Button disabled={busy} onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button
              variant={confirmVariant}
              busy={busy}
              onClick={() => {
                setBusy(true);
                setError(null);
                onConfirm().then(
                  () => {
                    setBusy(false);
                    setOpen(false);
                  },
                  (e: unknown) => {
                    setBusy(false);
                    setError(e);
                    // The browser may have closed it meanwhile; the failure must still show.
                    setOpen(true);
                  },
                );
              }}
            >
              {confirmLabel}
            </Button>
          </div>
        </Dialog>
      )}
    </>
  );
}

export function Progress({ value, max, label }: { value: number; max: number; label: string }) {
  const pct = max > 0 ? Math.min(100, Math.round((value / max) * 100)) : 0;
  return (
    <div
      className={s.progress}
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={max || undefined}
      aria-valuenow={max > 0 ? value : undefined}
    >
      {max > 0 ? (
        <div className={s.progressBar} style={{ width: `${pct}%` }} />
      ) : (
        <div className={cx(s.progressBar, s.progressIndeterminate)} />
      )}
    </div>
  );
}

/** A row of headline figures. `flat` when it sits inside a card. */
export function Tiles({
  label,
  flat = false,
  children,
}: {
  label: string;
  flat?: boolean;
  children: ReactNode;
}) {
  return (
    <ul className={cx(s.tiles, flat && s.tilesFlat)} aria-label={label}>
      {children}
    </ul>
  );
}

/** One headline figure with a line of context. */
export function Tile({
  label,
  value,
  note,
}: {
  label: string;
  value: ReactNode;
  note?: ReactNode;
}) {
  return (
    <li className={s.tile}>
      <span className={s.tileLabel}>{label}</span>
      <span className={s.tileValue}>{value}</span>
      {note && <span className={s.tileNote}>{note}</span>}
    </li>
  );
}
