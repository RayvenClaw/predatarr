import { type ReactNode, useEffect, useState } from "react";
import { Link } from "react-router";
import s from "../ui.module.css";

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
      {help && <PageHelp>{help.content}</PageHelp>}
    </>
  );
}

/**
 * A page's "How this page works": always folded when the page opens, a click away.
 */
export function PageHelp({ children }: { children: ReactNode }) {
  const [open, setOpen] = useState(false);
  return (
    <details className={s.help} open={open} onToggle={(e) => setOpen(e.currentTarget.open)}>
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
