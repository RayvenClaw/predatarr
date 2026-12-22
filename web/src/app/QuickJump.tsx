import { useEffect, useId, useLayoutEffect, useMemo, useState, type KeyboardEvent } from "react";
import { useLocation, useNavigate } from "react-router";
import { useInstances, useTargets } from "../api/queries";
import { cx, Dialog } from "../components/ui";
import { leaveThen, useDebounced } from "../lib/hooks";
import type { LibraryEntry } from "../pages/library/model";
import { useLibraryMatches } from "../pages/library/queries";
import { NAV_PAGES } from "./nav";
import { SETTINGS_GROUPS } from "./settingsGroups";
import s from "./QuickJump.module.css";

export interface Jump {
  key: string;
  label: string;
  /** Where it lives, shown beside the label: the nav group, "Instance", "Target"… */
  kind: string;
  to: string;
  /** What the page is for, under its name. */
  hint?: string;
}

const MAX_RESULTS = 12;
/** Library titles among them: enough to pick one, and the name search keeps its room. */
const MAX_TITLES = 6;

const ACTIONS: Jump[] = [
  { key: "a:instance", label: "Add an instance", kind: "Action", to: "/instances?add=1" },
  { key: "a:target", label: "New target", kind: "Action", to: "/targets/new" },
];

/** Pages with no item of their own in the navigation: reached from the indexer list or Settings. */
const LINKED_PAGES: Jump[] = [
  {
    key: "p:/indexers/requests",
    label: "Request log",
    kind: "Indexers",
    to: "/indexers/requests",
    hint: "Every search, RSS poll and download Radarr and Sonarr sent through predatarr.",
  },
  {
    key: "p:/indexers/clients",
    label: "Client keys",
    kind: "Indexers",
    to: "/indexers/clients",
    hint: "Keys for cross-seed, autobrr and other tools.",
  },
  {
    key: "p:/indexers/import",
    label: "Prowlarr import",
    kind: "Indexers",
    to: "/indexers/import",
    hint: "See which of Prowlarr's indexers predatarr can take over.",
  },
  ...SETTINGS_GROUPS.map((g) => ({
    key: `p:/settings/${g.id}`,
    label: g.title,
    kind: "Settings",
    to: `/settings/${g.id}`,
    hint: g.description,
  })),
];

/**
 * What the palette offers for `query`. With nothing typed: every page and action. Otherwise names
 * (pages, actions, instances, targets) that start with it, then a title search in Findings, then
 * the Library's titles (`library`, which arrive later, so a fresh Enter never depends on them), then
 * names that merely contain it or pages whose description does, so "set" + Enter opens Settings and "matrix" + Enter searches.
 */
export function jumpsFor(
  query: string,
  named: Jump[],
  library?: { items: LibraryEntry[]; total: number },
): Jump[] {
  const q = query.trim().toLowerCase();
  const nav: Jump[] = NAV_PAGES.map((n) => ({
    key: `p:${n.to}`,
    label: n.label,
    kind: n.group,
    to: n.to + (n.search ?? ""),
    hint: n.hint,
  }));
  const pages = [...nav, ...LINKED_PAGES];
  if (!q) return [...pages, ...ACTIONS];
  const all = [...pages, ...ACTIONS, ...named];
  const starts = all.filter((j) => j.label.toLowerCase().startsWith(q));
  // A page is also found by a word of what it is for ("subtitle" finds Targets), from three
  // letters on, where a word start stops matching most descriptions.
  const described = (j: Jump) =>
    q.length >= 3 &&
    !!j.hint
      ?.toLowerCase()
      .split(/[^a-z*]+/)
      .some((w) => w.startsWith(q));
  const contains = all.filter(
    (j) =>
      !j.label.toLowerCase().startsWith(q) && (j.label.toLowerCase().includes(q) || described(j)),
  );
  const search: Jump = {
    key: "s:findings",
    label: `Search findings for “${query.trim()}”`,
    kind: "Findings",
    to: `/findings?${new URLSearchParams({ q: query.trim().slice(0, 200) }).toString()}`,
  };
  const titles: Jump[] = (library?.items ?? []).map((t) => ({
    key: `l:${t.id}`,
    label: t.year ? `${t.title} (${t.year})` : t.title,
    kind: t.media === "movie" ? "Movie" : "Series",
    to: `/library/${t.id}`,
    hint: t.instance_name,
  }));
  if (library && library.total > titles.length) {
    titles.push({
      key: "s:library",
      label: `All ${library.total} matches in the Library`,
      kind: "Library",
      to: `/library?${new URLSearchParams({ q: query.trim().slice(0, 200) }).toString()}`,
    });
  }
  return [...starts, search, ...titles, ...contains].slice(0, MAX_RESULTS);
}

/** Ctrl+K (⌘K on a Mac) opens the palette from anywhere. */
export function useQuickJumpShortcut(open: () => void) {
  useEffect(() => {
    const onKey = (e: globalThis.KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === "k") {
        e.preventDefault();
        open();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open]);
}

/** True while the user types into a field, where a bare key is text, not a shortcut. */
const typing = (t: EventTarget | null) =>
  t instanceof HTMLElement &&
  (t.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(t.tagName));

/** "/" focuses the page's own search field (marked `data-page-search`), when it has one. */
export function usePageSearchShortcut() {
  useEffect(() => {
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key !== "/" || e.ctrlKey || e.metaKey || e.altKey || typing(e.target)) return;
      const field = document.querySelector<HTMLInputElement>("main [data-page-search]");
      if (!field) return;
      e.preventDefault();
      field.focus();
      field.select();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}

export const shortcutLabel = () =>
  typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.userAgent) ? "⌘K" : "Ctrl K";

/** The list and its input. Mounted only while open, so instances and targets load on demand. */
function Palette({ onDone }: { onDone: () => void }) {
  const navigate = useNavigate();
  const location = useLocation();
  const here = location.pathname + location.search;
  const instances = useInstances();
  const targets = useTargets();
  const [query, setQuery] = useState("");
  // By key, not place: when titles arrive, the highlight (and Enter) stays on its option.
  const [active, setActive] = useState<string | null>(null);
  const listId = useId();

  const named = useMemo<Jump[]>(
    () => [
      ...(instances.data ?? []).map((i) => ({
        key: `i:${i.id}`,
        label: i.name,
        kind: "Instance",
        to: `/instances/${i.id}`,
      })),
      ...(targets.data ?? []).map((t) => ({
        key: `t:${t.id}`,
        label: t.name,
        kind: "Target",
        to: `/targets/${t.id}`,
      })),
    ],
    [instances.data, targets.data],
  );
  const settled = useDebounced(query.trim(), 250);
  const matches = useLibraryMatches(settled, MAX_TITLES);
  const library = query.trim().length >= 2 ? matches.data : undefined;
  const jumps = useMemo(() => jumpsFor(query, named, library), [query, named, library]);
  const current = Math.max(
    0,
    jumps.findIndex((j) => j.key === active),
  );

  // The list scrolls on short screens: keep the highlighted option in sight.
  useLayoutEffect(() => {
    document.getElementById(`${listId}-${current}`)?.scrollIntoView({ block: "nearest" });
  }, [current, listId]);

  const go = (j: Jump | undefined) => {
    if (!j) return;
    // Like a link, a jump asks before dropping unsaved changes (the leave prompt), and asks within
    // the page too: a dialog held in the query string (?add=1, ?edit=1) closes when only that
    // changes. One to the very same address changes nothing and is no jump.
    const to = new URL(j.to, window.location.origin);
    onDone();
    if (to.pathname + to.search !== here) leaveThen(() => void navigate(j.to));
  };

  function onKeyDown(e: KeyboardEvent<HTMLInputElement>) {
    // Keys that pick or commit an IME candidate belong to the IME (Safari reports keyCode 229).
    if (e.nativeEvent.isComposing || e.keyCode === 229) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const step = e.key === "ArrowDown" ? 1 : -1;
      setActive(jumps[(current + step + jumps.length) % Math.max(1, jumps.length)]?.key ?? null);
    } else if (e.key === "Enter") {
      e.preventDefault();
      go(jumps[current]);
    }
  }

  return (
    <>
      <input
        className={s.input}
        role="combobox"
        aria-label="Go to"
        aria-expanded="true"
        aria-controls={listId}
        aria-activedescendant={jumps[current] ? `${listId}-${current}` : undefined}
        aria-autocomplete="list"
        placeholder="Go to a page, instance, target or title, or search findings…"
        autoComplete="off"
        spellCheck={false}
        autoCapitalize="none"
        maxLength={200}
        value={query}
        onChange={(e) => {
          setQuery(e.target.value);
          setActive(null);
        }}
        onKeyDown={onKeyDown}
      />
      {/* Focus stays in the input: the scrolling list is no Tab stop, and a click (on an option
          or the scrollbar) does not take focus either. */}
      <ul
        id={listId}
        role="listbox"
        aria-label="Results"
        className={s.list}
        tabIndex={-1}
        onMouseDown={(e) => e.preventDefault()}
      >
        {jumps.map((j, i) => (
          <li
            key={j.key}
            id={`${listId}-${i}`}
            role="option"
            // The name alone; the description is read after it.
            aria-labelledby={`${listId}-${i}-name`}
            aria-describedby={j.hint ? `${listId}-${i}-hint` : undefined}
            aria-selected={i === current}
            className={cx(s.option, i === current && s.current)}
            onMouseMove={() => setActive(j.key)}
            onClick={() => go(j)}
          >
            <span className={s.text}>
              <span id={`${listId}-${i}-name`} className={s.label}>
                {j.label}
              </span>
              {j.hint && (
                <span id={`${listId}-${i}-hint`} className={s.hint}>
                  {j.hint}
                </span>
              )}
            </span>
            <span className={s.kind}>{j.kind}</span>
          </li>
        ))}
        {jumps.length === 0 && <li className={s.empty}>Nothing matches.</li>}
      </ul>
      <p className={s.keys} aria-hidden="true">
        ↑ ↓ to move · Enter to open · Esc to close
      </p>
    </>
  );
}

export function QuickJump({
  open,
  onOpenChange,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  if (!open) return null;
  return (
    <Dialog onClose={() => onOpenChange(false)} className={s.dialog} aria-label="Go to">
      <Palette onDone={() => onOpenChange(false)} />
    </Dialog>
  );
}
