import { memo, useEffect, useRef, useState } from "react";
import { LoadMore } from "../../components/LoadMore";
import { Link, useLocation, useNavigate, useSearchParams } from "react-router";
import { SearchBox } from "../../components/SearchBox";
import { Tabs } from "../../components/Tabs";
import {
  Button,
  Card,
  Confirm,
  Checkbox,
  Chip,
  EmptyState,
  NoMatches,
  ErrorState,
  ErrorText,
  PageHeader,
  RelTime,
  Select,
  Skeleton,
  Skeletons,
  cx,
  ui,
} from "../../components/ui";
import { formatCount, label, plural } from "../../lib/format";
import { CandidateDrawer, Cover } from "./CandidateDrawer";
import {
  FORMAT_LABEL,
  RUN_OUTCOME_LABEL,
  SOURCE_LABEL,
  STATE_LABEL,
  SEASONS_AHEAD_MAX,
  STATE_TONE,
  CATALOGS,
  VIEWS,
  formatPartialDate,
  mappingText,
  planText,
  quarters,
  reasonText,
  type Candidate,
  type ViewKey,
} from "./model";
import { useCandidates, useDiscoveryAction, useDiscoveryStatus, useRunNow } from "./queries";
import s from "./Discovery.module.css";
import { HELP } from "../../app/help";

/** The longest search the box takes (and the URL is trusted with). */
const Q_MAX = 200;

/** The states approving can act on (src/discover/service.rs). */
const ADDABLE: readonly string[] = ["proposed", "failed"];

const BULK_VERB = { approve: "Approved", reject: "Rejected", reset: "Reset" } as const;

/** The formats the filter offers: music and "other" are never series. */
const FORMATS = Object.keys(FORMAT_LABEL).filter((k) => k !== "OTHER" && k !== "MUSIC");

function StatusBar() {
  const status = useDiscoveryStatus();
  const run = useRunNow();
  // Kitsu and Jikan are searched on top of AniList for this check only, whatever the
  // automatic-fallback settings say.
  const [backups, setBackups] = useState(false);
  const st = status.data;
  return (
    <Card className={s.statusBar}>
      <div className={s.statusText}>
        {status.isPending && <Skeleton width="16rem" />}
        {status.isError && !status.data && (
          <ErrorState stale error={status.error} onRetry={() => void status.refetch()} />
        )}
        {st && (
          <>
            <span>
              {st.running ? (
                "Checking the sources now…"
              ) : st.last_run ? (
                <>
                  Last checked <RelTime at={st.last_run.started_at} />
                </>
              ) : (
                "Never checked"
              )}
            </span>
            {st.last_run?.outcome && st.last_run.outcome !== "ok" && !st.running && (
              <Chip tone={st.last_run.outcome === "failed" ? "danger" : "warn"}>
                Last check {label(RUN_OUTCOME_LABEL, st.last_run.outcome)}
              </Chip>
            )}
            <span className={ui.hint}>
              {st.enabled ? (
                <>
                  Next check <RelTime at={st.next_run_at} upcoming />
                </>
              ) : (
                "Automatic checks are off"
              )}
              {" · "}
              {formatCount(st.writes_last_24h)} of {formatCount(st.max_adds_per_day)} Sonarr and
              Radarr changes in the last 24 hours
            </span>
          </>
        )}
      </div>
      <div className={s.statusActions}>
        <Link className={ui.hint} to="/discovery">
          Rules and settings
        </Link>
        <Checkbox
          label="Also search backup sources"
          hint="Kitsu and Jikan, even though AniList is up."
          checked={backups}
          onChange={setBackups}
        />
        <Button size="sm" busy={run.isPending || st?.running} onClick={() => run.mutate(backups)}>
          Check now
        </Button>
      </div>
      <ErrorText error={run.error} />
    </Card>
  );
}

/** Memoized: ticking one row of a long list must not render every other row again. */
const Row = memo(function Row({
  c,
  selected,
  onToggle,
  onOpen,
}: {
  c: Candidate;
  selected: boolean;
  onToggle: (id: number) => void;
  onOpen: (id: number) => void;
}) {
  const d = c.decision;
  const reason = reasonText(d?.reason);
  return (
    <li className={s.row}>
      <input
        type="checkbox"
        className={s.rowCheck}
        aria-label={`Select ${c.title}`}
        checked={selected}
        onChange={() => onToggle(c.anilist_id)}
      />
      <Cover id={c.anilist_id} has={c.has_cover} title={c.title} small />
      <div className={s.rowMain}>
        <button type="button" className={s.rowTitle} onClick={() => onOpen(c.anilist_id)}>
          {c.title}
        </button>
        <span className={ui.hint}>
          {formatPartialDate(c.start)} · {FORMAT_LABEL[c.format] ?? c.format}
          {c.episodes ? ` · ${plural(c.episodes, "episode")}` : ""}
          {c.studios.length > 0 && ` · ${c.studios.join(", ")}`}
          {c.source === "anilist" && ` · ${formatCount(c.popularity)} AniList users`}
          {c.language && ` · ${c.language}`}
        </span>
        <span className={s.rowChips}>
          {d && (
            <Chip tone={STATE_TONE[d.state]} title={reason}>
              {STATE_LABEL[d.state]}
            </Chip>
          )}
          <Chip tone={c.mapping?.confidence === "confirmed" ? "outline" : "warn"}>
            {mappingText(c.mapping)}
            {c.mapping?.confidence === "inferred" && " (inferred)"}
          </Chip>
          {c.is_sequel && <Chip tone="outline">Sequel</Chip>}
          {c.source !== "anilist" && <Chip tone="warn">Via {label(SOURCE_LABEL, c.source)}</Chip>}
        </span>
        {(reason || d?.plan) && (
          <span className={ui.hint}>
            {d?.plan && d.state === "proposed" ? `Plan: ${planText(d.plan)}` : reason}
          </span>
        )}
      </div>
    </li>
  );
});

export function UpcomingPage() {
  const [params, setParams] = useSearchParams();
  const view = (VIEWS.find((v) => v.key === params.get("view"))?.key ?? "proposed") as ViewKey;
  const season = params.get("season") ?? "";
  const catalog = CATALOGS.find((c) => c.key === params.get("catalog"))?.key;
  // From the URL, so only a format the filter offers reaches the API.
  const format = FORMATS.find((f) => f === params.get("format")) ?? "";
  // The URL holds the search as typed (SearchBox follows it back and forward); the API gets it
  // trimmed.
  const q = (params.get("q") ?? "").slice(0, Q_MAX);
  // The current season and every one the window can reach, whatever the setting is now: shows
  // found under a larger setting stay listed.
  // Read the clock once, on mount (a lazy initializer keeps render pure).
  const [seasons] = useState(() => quarters(new Date(), SEASONS_AHEAD_MAX + 1));
  const quarter = seasons.find((x) => x.key === season);

  const states = VIEWS.find((v) => v.key === view)?.states ?? [];
  const list = useCandidates({
    state: states.join(","),
    catalog,
    q: q.trim() || undefined,
    format: format || undefined,
    from: quarter?.from,
    to: quarter?.to,
  });
  const items = list.data?.pages.flatMap((p) => p.items) ?? [];
  const [selected, setSelected] = useState<Set<number>>(new Set());
  // What a bulk action acts on: the ticked shows still listed. One ticked while a new search
  // loaded, or one a refresh moved out of this view, is off the screen and out of it.
  const pickedItems = items.filter((i) => selected.has(i.anilist_id));
  const picked = pickedItems.map((i) => i.anilist_id);
  // Movies go to Radarr, shows to Sonarr; a mixed selection goes to both. What was added, rejected
  // or is on its way has nothing left to add.
  const addable = pickedItems.filter((i) => ADDABLE.includes(i.decision?.state ?? ""));
  const arrs = [...new Set(addable.map((i) => (i.format === "MOVIE" ? "Radarr" : "Sonarr")))];
  const target = arrs.sort().reverse().join(" and ");
  const action = useDiscoveryAction();
  // What the last bulk action did, shown where the bar was: the selection, and the bar with it,
  // is gone after an action.
  const [note, setNote] = useState("");
  // A new selection begins the next action, so clearing that selection must not bring the old
  // note (and its announcement) back.
  if (picked.length > 0 && note) setNote("");
  // An action done and Clear take the bar away, and with it the focused button: focus would fall
  // to <body>. It goes to the action's result, said where the bar was (Tab goes on into the list
  // from there), or after Clear, which says nothing, to the list's select-all; unless something
  // else took it, or the bar stays for shows ticked while the action ran.
  const bar = useRef<HTMLDivElement>(null);
  const noteRef = useRef<HTMLParagraphElement>(null);
  const selectAll = useRef<HTMLInputElement>(null);
  const [barGone, setBarGone] = useState<{ to: "note" | "list" } | null>(null);
  useEffect(() => {
    if (!barGone || bar.current) return;
    const at = document.activeElement;
    if (!at || at === document.body || at.id === "main")
      (barGone.to === "note" ? noteRef : selectAll).current?.focus();
  }, [barGone]);

  // The open show is ?show=, so it can be linked and survives a reload. Opening it from the
  // list adds one history entry, so Back closes it (on a phone the sheet fills the screen);
  // closing removes that entry again. One reached through a link is closed by replacing it.
  const showParam = Number(params.get("show"));
  const open = Number.isSafeInteger(showParam) && showParam > 0 ? showParam : null;
  const location = useLocation();
  const navigate = useNavigate();
  const openedHere = (location.state as { drawer?: boolean } | null)?.drawer === true;
  const openDrawer = (id: number) => {
    const switching = params.has("show");
    const next = new URLSearchParams(params);
    next.set("show", String(id));
    setParams(next, { replace: switching, state: switching ? location.state : { drawer: true } });
  };
  const closeDrawer = () => {
    if (openedHere) {
      void navigate(-1);
      return;
    }
    const next = new URLSearchParams(params);
    next.delete("show");
    setParams(next, { replace: true });
  };

  /** Set (or with "" drop) URL parameters; the list they filter starts a new selection. */
  const setFilters = (patch: Record<string, string>, replace = false) => {
    const next = new URLSearchParams(params);
    for (const [key, value] of Object.entries(patch)) {
      if (value) next.set(key, value);
      else next.delete(key);
    }
    // A replace keeps the entry's marker: a search that settles just after a show was opened
    // lands on the show's entry, and closing it must still go back.
    setParams(next, { replace, state: replace ? location.state : undefined });
    setSelected(new Set());
    // The last action's result and error belong to the list it was taken on. One still running
    // is left to finish, so what it did, or that it failed, is still told.
    setNote("");
    if (!action.isPending) action.reset();
  };
  // Back undoes a season or format filter, as on the other list pages. A search does not step
  // back through what was typed, and the views switch like the instance page's tabs.
  const setParam = (key: string, value: string) =>
    setFilters({ [key]: value }, key === "q" || key === "view");
  const filtered = q.trim() !== "" || !!quarter || !!format;
  const toggle = (id: number) =>
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  const bulk = (kind: "approve" | "reject" | "reset") => {
    setNote("");
    const ids = picked;
    // Never rejects: a failure shows once, under the bar, for all three.
    return action
      .mutateAsync(
        { action: kind, ids },
        {
          onSuccess: (r) => {
            const left = r.skipped.length;
            setNote(
              `${BULK_VERB[kind]} ${plural(r.affected.length, "title")}.` +
                (left > 0
                  ? ` ${formatCount(left)} left as they are: their state doesn't allow that, or a conflict needs a TVDB or TMDB pick first.`
                  : ""),
            );
            // Only the shows sent: ones ticked since, under a new view or filter, stay ticked.
            const done = new Set(ids);
            setSelected((prev) => new Set([...prev].filter((id) => !done.has(id))));
            setBarGone({ to: "note" });
          },
        },
      )
      .catch(() => {});
  };
  const allSelected = items.length > 0 && items.every((i) => selected.has(i.anilist_id));

  // Every view shows the same filters and list, over its own decision states.
  const panel = (
    <>
      <div className={cx(ui.toolbar, s.filters)}>
        <SearchBox
          id="upcoming-search"
          label="Search titles"
          placeholder="Search titles…"
          value={q}
          onChange={(v) => setParam("q", v.trim() ? v.slice(0, Q_MAX) : "")}
        />
        <Select
          aria-label="Season"
          value={season}
          onChange={(e) => setParam("season", e.target.value)}
        >
          <option value="">All seasons</option>
          {seasons.map((x) => (
            <option key={x.key} value={x.key}>
              {x.label}
            </option>
          ))}
        </Select>
        <Select
          aria-label="Format"
          value={format}
          onChange={(e) => setParam("format", e.target.value)}
        >
          <option value="">All formats</option>
          {FORMATS.map((k) => (
            <option key={k} value={k}>
              {FORMAT_LABEL[k]}
            </option>
          ))}
        </Select>
      </div>

      {picked.length > 0 && (
        <div ref={bar} className={s.bulk} role="region" aria-label="Selection">
          <span>{formatCount(picked.length)} selected</span>
          {addable.length > 0 && (
            <Confirm
              trigger={
                <Button variant="primary" size="sm" busy={action.isPending}>
                  Add to {target}
                </Button>
              }
              title={`Add ${plural(picked.length, "title")} to ${target}?`}
              description="Each one is added as its rule says. Titles that wait for a TVDB or TMDB pick stay here."
              confirmLabel={`Add to ${target}`}
              confirmVariant="primary"
              onConfirm={() => bulk("approve")}
            />
          )}
          <Button size="sm" disabled={action.isPending} onClick={() => void bulk("reject")}>
            Reject
          </Button>
          <Confirm
            trigger={
              <Button size="sm" variant="ghost" disabled={action.isPending}>
                Reset
              </Button>
            }
            title={`Reset ${plural(picked.length, "title")}?`}
            description="What was decided for them is forgotten, and they are checked against your rules again."
            confirmLabel="Reset"
            onConfirm={() => bulk("reset")}
          />
          <Button
            size="sm"
            variant="ghost"
            onClick={() => {
              setSelected(new Set());
              setBarGone({ to: "list" });
            }}
          >
            Clear selection
          </Button>
        </div>
      )}
      {/* Focusable from script: a finished bulk action hands focus here. */}
      <p ref={noteRef} className={cx(ui.hint, s.note)} role="status" tabIndex={-1}>
        {picked.length === 0 ? note : ""}
      </p>
      <ErrorText error={action.error} />

      {list.isPending && (
        <Skeletons className={s.list} label="Loading titles…">
          <Skeleton height="5rem" />
          <Skeleton height="5rem" />
          <Skeleton height="5rem" />
        </Skeletons>
      )}
      {/* A failed Load more is told at its button, and Retry there loads that page only. */}
      {list.isError && !list.isFetchNextPageError && (
        <ErrorState stale={!!list.data} error={list.error} onRetry={() => void list.refetch()} />
      )}
      {list.isSuccess && items.length === 0 && (
        <Card>
          {filtered ? (
            <NoMatches onClear={() => setFilters({ q: "", season: "", format: "" })}>
              Nothing in this view matches the search and filters.
            </NoMatches>
          ) : (
            <EmptyState title="Nothing here">
              {view === "proposed"
                ? "Nothing waits for review. Check your discovery rules, or check the sources now."
                : "Nothing in this view."}
            </EmptyState>
          )}
        </Card>
      )}
      {items.length > 0 && (
        <>
          <label className={s.selectAll}>
            <input
              ref={selectAll}
              type="checkbox"
              checked={allSelected}
              onChange={() =>
                setSelected(allSelected ? new Set() : new Set(items.map((i) => i.anilist_id)))
              }
            />
            Select all shown ({formatCount(items.length)})
          </label>
          <ul className={s.list}>
            {items.map((c) => (
              <Row
                key={c.anilist_id}
                c={c}
                selected={selected.has(c.anilist_id)}
                onToggle={toggle}
                onOpen={openDrawer}
              />
            ))}
          </ul>
          <LoadMore query={list} />
        </>
      )}
    </>
  );

  return (
    <>
      <PageHeader
        title="Upcoming"
        help={HELP.upcoming}
        description="Announced anime, series and movies that match your discovery rules. Pick what goes to Sonarr or Radarr."
      />
      <StatusBar />
      <div className={s.catalogs} role="group" aria-label="Catalog">
        <button
          type="button"
          className={ui.sectionLink}
          aria-pressed={!catalog}
          onClick={() => setParam("catalog", "")}
        >
          All
        </button>
        {CATALOGS.map((c) => (
          <button
            key={c.key}
            type="button"
            className={ui.sectionLink}
            aria-pressed={catalog === c.key}
            onClick={() => setParam("catalog", c.key)}
          >
            {c.label}
          </button>
        ))}
      </div>
      <Tabs
        label="Show"
        value={view}
        onChange={(v) => setParam("view", v === "proposed" ? "" : v)}
        panelClassName={s.viewPanel}
        tabs={VIEWS.map((v) => ({ value: v.key, label: v.label, panel }))}
      />
      <CandidateDrawer id={open} onClose={closeDrawer} />
    </>
  );
}
