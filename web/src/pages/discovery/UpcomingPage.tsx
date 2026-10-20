import { useMemo, useState } from "react";
import { Link, useSearchParams } from "react-router";
import {
  Alert,
  Button,
  Card,
  Chip,
  EmptyState,
  ErrorState,
  ErrorText,
  PageHeader,
  Select,
  Skeleton,
  ui,
} from "../../components/ui";
import { formatCount, formatRelative } from "../../lib/format";
import { useDebounced } from "../../lib/hooks";
import { CandidateDrawer, Cover } from "./CandidateDrawer";
import {
  FORMAT_LABEL,
  STATE_LABEL,
  STATE_TONE,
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

function StatusBar() {
  const status = useDiscoveryStatus();
  const run = useRunNow();
  const st = status.data;
  return (
    <Card className={s.statusBar}>
      <div className={s.statusText}>
        {status.isPending && <Skeleton width="16rem" />}
        {st && (
          <>
            <span>
              {st.running
                ? "Checking AniList now…"
                : st.last_run
                  ? `Last checked ${formatRelative(st.last_run.started_at)}`
                  : "Never checked"}
            </span>
            {st.last_run?.outcome && st.last_run.outcome !== "ok" && !st.running && (
              <Chip tone={st.last_run.outcome === "failed" ? "danger" : "warn"}>
                last run {st.last_run.outcome}
              </Chip>
            )}
            <span className={ui.hint}>
              {st.enabled ? `next ${formatRelative(st.next_run_at)}` : "automatic checks are off"}
              {" · "}
              {st.writes_last_24h}/{st.max_adds_per_day} Sonarr changes today
            </span>
          </>
        )}
      </div>
      <div className={s.statusActions}>
        <Link className={ui.hint} to="/discovery">
          Rules & settings
        </Link>
        <Button size="sm" busy={run.isPending || st?.running} onClick={() => run.mutate()}>
          Check now
        </Button>
      </div>
      <ErrorText error={run.error} />
    </Card>
  );
}

function Row({
  c,
  selected,
  onToggle,
  onOpen,
}: {
  c: Candidate;
  selected: boolean;
  onToggle: () => void;
  onOpen: () => void;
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
        onChange={onToggle}
      />
      <Cover id={c.anilist_id} has={c.has_cover} title={c.title} small />
      <div className={s.rowMain}>
        <button type="button" className={s.rowTitle} onClick={onOpen}>
          {c.title}
        </button>
        <span className={ui.hint}>
          {formatPartialDate(c.start)} · {FORMAT_LABEL[c.format] ?? c.format}
          {c.episodes ? ` · ${c.episodes} eps` : ""}
          {c.studios.length > 0 && ` · ${c.studios.join(", ")}`}
          {c.source === "anilist" && ` · ${formatCount(c.popularity)} on lists`}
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
          {c.source !== "anilist" && <Chip tone="warn">via {c.source}</Chip>}
        </span>
        {(reason || d?.plan) && (
          <span className={ui.hint}>
            {d?.plan && d.state === "proposed" ? `Will: ${planText(d.plan)}` : reason}
          </span>
        )}
      </div>
    </li>
  );
}

export function UpcomingPage() {
  const [params, setParams] = useSearchParams();
  const view = (VIEWS.find((v) => v.key === params.get("view"))?.key ?? "proposed") as ViewKey;
  const season = params.get("season") ?? "";
  const format = params.get("format") ?? "";
  const [q, setQ] = useState(params.get("q") ?? "");
  const debouncedQ = useDebounced(q.trim(), 300);
  const seasons = useMemo(() => quarters(new Date(), 4), []);
  const quarter = seasons.find((x) => x.key === season);

  const states = VIEWS.find((v) => v.key === view)?.states ?? [];
  const list = useCandidates({
    state: states.join(","),
    q: debouncedQ || undefined,
    format: format || undefined,
    from: quarter?.from,
    to: quarter?.to,
  });
  const items = list.data?.pages.flatMap((p) => p.items) ?? [];
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [open, setOpen] = useState<number | null>(null);
  const action = useDiscoveryAction();

  const setParam = (key: string, value: string) => {
    const next = new URLSearchParams(params);
    if (value) next.set(key, value);
    else next.delete(key);
    setParams(next, { replace: true });
    setSelected(new Set());
  };
  const toggle = (id: number) =>
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  const bulk = (kind: "approve" | "reject" | "reset") =>
    action.mutate(
      { action: kind, ids: [...selected] },
      { onSuccess: () => setSelected(new Set()) },
    );
  const allSelected = items.length > 0 && items.every((i) => selected.has(i.anilist_id));

  return (
    <>
      <PageHeader
        title="Upcoming anime"
        description="Announced shows that match your discovery rules. Pick what goes to Sonarr."
      />
      <StatusBar />

      <div className={ui.tabs} role="tablist" aria-label="Show">
        {VIEWS.map((v) => (
          <button
            key={v.key}
            type="button"
            role="tab"
            aria-selected={v.key === view}
            className={ui.tab}
            onClick={() => setParam("view", v.key === "proposed" ? "" : v.key)}
          >
            {v.label}
          </button>
        ))}
      </div>

      <div className={s.filters}>
        <input
          className={ui.input}
          type="search"
          data-page-search
          aria-label="Search titles"
          placeholder="Search titles"
          maxLength={200}
          value={q}
          onChange={(e) => {
            setQ(e.target.value);
            setParam("q", e.target.value.trim());
          }}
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
          {Object.entries(FORMAT_LABEL)
            .filter(([k]) => k !== "OTHER" && k !== "MUSIC")
            .map(([k, l]) => (
              <option key={k} value={k}>
                {l}
              </option>
            ))}
        </Select>
      </div>

      {selected.size > 0 && (
        <div className={s.bulk} role="region" aria-label="Selection">
          <span>{selected.size} selected</span>
          <Button
            variant="primary"
            size="sm"
            busy={action.isPending}
            onClick={() => bulk("approve")}
          >
            Add to Sonarr
          </Button>
          <Button size="sm" disabled={action.isPending} onClick={() => bulk("reject")}>
            Reject
          </Button>
          <Button
            size="sm"
            variant="ghost"
            disabled={action.isPending}
            onClick={() => bulk("reset")}
          >
            Reset
          </Button>
          <Button size="sm" variant="ghost" onClick={() => setSelected(new Set())}>
            Clear
          </Button>
        </div>
      )}
      {action.data && action.data.skipped.length > 0 && (
        <Alert tone="info" icon="i">
          {action.data.skipped.length} of the selected shows were left as they are (their state
          doesn&apos;t allow that action; a conflict needs a TVDB pick first).
        </Alert>
      )}
      <ErrorText error={action.error} />

      {list.isPending && (
        <div className={s.list}>
          <Skeleton height="5rem" />
          <Skeleton height="5rem" />
          <Skeleton height="5rem" />
        </div>
      )}
      {list.isError && <ErrorState error={list.error} onRetry={() => void list.refetch()} />}
      {list.isSuccess && items.length === 0 && (
        <Card>
          <EmptyState title="Nothing here">
            {view === "proposed"
              ? "No shows wait for review. Check your discovery rules, or check AniList now."
              : "No shows in this view."}
          </EmptyState>
        </Card>
      )}
      {items.length > 0 && (
        <>
          <label className={s.selectAll}>
            <input
              type="checkbox"
              checked={allSelected}
              onChange={() =>
                setSelected(allSelected ? new Set() : new Set(items.map((i) => i.anilist_id)))
              }
            />
            Select all shown ({items.length})
          </label>
          <ul className={s.list}>
            {items.map((c) => (
              <Row
                key={c.anilist_id}
                c={c}
                selected={selected.has(c.anilist_id)}
                onToggle={() => toggle(c.anilist_id)}
                onOpen={() => setOpen(c.anilist_id)}
              />
            ))}
          </ul>
          {list.hasNextPage && (
            <Button busy={list.isFetchingNextPage} onClick={() => void list.fetchNextPage()}>
              Load more
            </Button>
          )}
        </>
      )}
      <CandidateDrawer id={open} onClose={() => setOpen(null)} />
    </>
  );
}
