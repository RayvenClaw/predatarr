import { useMutation, useQueryClient } from "@tanstack/react-query";
import { LoadMore } from "../../components/LoadMore";
import { InstanceSelect } from "../../components/InstanceSelect";
import { useEffect, useRef, useState } from "react";
import { Link, useSearchParams } from "react-router";
import { api, unwrap } from "../../api/client";
import { SearchBox } from "../../components/SearchBox";
import { useInstances } from "../../api/queries";
import {
  Alert,
  Button,
  Card,
  Chip,
  EmptyState,
  NoMatches,
  ErrorState,
  ErrorText,
  Field,
  Loading,
  PageHeader,
  RelTime,
  Select,
  Table,
  Tile,
  Tiles,
  ui,
  cx,
} from "../../components/ui";
import { formatCount, plural } from "../../lib/format";
import { Segmented } from "../../components/RangePicker";
import { AliasesDialog } from "./AliasesDialog";
import {
  MATCH_TEXT,
  SKIP_REASON,
  SOURCE_NAME,
  sourceError,
  titleKeys,
  useRenames,
  useTitles,
  useTitleSources,
  useTitleStats,
  type ListFilter,
  type MatchResult,
  type TitleItem,
  type TitleStat,
} from "./queries";
import s from "./Titles.module.css";
import { Yield } from "./Yield";

function Sources() {
  const qc = useQueryClient();
  const sources = useTitleSources();
  const refresh = useMutation({
    mutationFn: (source: string) =>
      unwrap(api.POST("/api/v1/titles/refresh", { body: { source } })),
    onSuccess: () => void qc.invalidateQueries({ queryKey: titleKeys.sources }),
  });
  const d = sources.data;
  // A finished pass has resolved titles: the list and any open item show what it found. (It
  // writes no renames; those come from matching releases.)
  const running = !!d?.sources.some((x) => x.running);
  const wasRunning = useRef(running);
  useEffect(() => {
    if (wasRunning.current && !running) {
      void qc.invalidateQueries({ queryKey: titleKeys.lists });
      void qc.invalidateQueries({ queryKey: titleKeys.details });
    }
    wasRunning.current = running;
  }, [running, qc]);
  return (
    <Card aria-label="Sources">
      <div className={s.stack}>
        <h2 className={cx(ui.cardTitle, ui.flush)}>Where the titles come from</h2>
        {sources.isPending && <Loading />}
        {sources.isError && (
          <ErrorState
            stale={!!sources.data}
            title="Could not load the sources"
            error={sources.error}
            onRetry={() => void sources.refetch()}
          />
        )}
        {d && (
          <>
            <Tiles label="Title counts" flat>
              <Tile label="Library titles" value={formatCount(d.items)} />
              <Tile label="With a language title" value={formatCount(d.resolved)} />
              <Tile label="Used for matching" value={formatCount(d.indexed)} />
            </Tiles>
            <ul className={cx(ui.list, ui.divided)} aria-label="Sources">
              {d.sources.map((src) => (
                <li key={src.source} className={ui.row}>
                  <span className={ui.rowMain}>
                    <span className={ui.rowTitle}>{SOURCE_NAME[src.source] ?? src.source}</span>
                    <span className={ui.rowMeta}>
                      <Chip
                        tone={
                          src.running
                            ? "info"
                            : src.status === "ok"
                              ? "ok"
                              : src.status === "error"
                                ? "danger"
                                : "neutral"
                        }
                      >
                        {src.running
                          ? "Running"
                          : src.status === "never"
                            ? "Not run yet"
                            : src.status === "ok"
                              ? "Up to date"
                              : "Failed"}
                      </Chip>
                      {src.last_ok_at && (
                        <span>
                          Last updated <RelTime at={src.last_ok_at} />
                        </span>
                      )}
                      {src.rows_kept > 0 && <span>{plural(src.rows_kept, "title")}</span>}
                    </span>
                    {src.last_error && (
                      <span role="status">
                        {sourceError(src.last_error)} The titles from before are kept.
                      </span>
                    )}
                  </span>
                  <Button
                    onClick={() => refresh.mutate(src.source)}
                    busy={refresh.isPending && refresh.variables === src.source}
                    disabled={src.running}
                    aria-label={`Update now: ${SOURCE_NAME[src.source] ?? src.source}`}
                  >
                    Update now
                  </Button>
                </li>
              ))}
            </ul>
            <ErrorText error={refresh.error} />
          </>
        )}
      </div>
    </Card>
  );
}

/** An instance's name, linked to its page; nothing while the instances load. */
function InstanceLink({ id, names }: { id: number; names: Map<number, string> }) {
  const name = names.get(id);
  return name ? <Link to={`/instances/${id}`}>{name}</Link> : null;
}

function Tester() {
  const instances = useInstances();
  const enabled = instances.data?.filter((i) => i.settings.titles_enabled) ?? [];
  const only = instances.data?.length === 1 ? instances.data[0] : undefined;
  const [instance, setInstance] = useState("");
  const [release, setRelease] = useState("");
  const chosen = instance || String(enabled[0]?.id ?? "");
  const check = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/titles/match", {
          body: { instance_id: Number(chosen), release_title: release.trim() },
        }),
      ),
  });
  const r: MatchResult | undefined = check.data;
  return (
    <Card aria-label="Try a release name">
      <div className={s.stack}>
        <h2 className={cx(ui.cardTitle, ui.flush)}>Try a release name</h2>
        {instances.data && enabled.length === 0 ? (
          <p className={ui.hint}>
            Switch on “Use language titles” in{" "}
            {only ? (
              <Link to={`/instances/${only.id}?tab=settings`}>the settings of {only.name}</Link>
            ) : (
              <Link to="/instances">an instance&apos;s settings</Link>
            )}{" "}
            to try names against its library.
          </p>
        ) : (
          <form
            className={s.stack}
            onSubmit={(e) => {
              e.preventDefault();
              if (release.trim() && chosen) check.mutate();
            }}
          >
            <div className={s.two}>
              <Field label="Instance">
                {(p) => (
                  <Select
                    {...p}
                    value={chosen}
                    onChange={(e) => {
                      check.reset();
                      setInstance(e.target.value);
                    }}
                  >
                    {enabled.map((i) => (
                      <option key={i.id} value={i.id}>
                        {i.name}
                      </option>
                    ))}
                  </Select>
                )}
              </Field>
              <Field label="Release name">
                {(p) => (
                  <input
                    {...p}
                    className={ui.input}
                    value={release}
                    maxLength={512}
                    placeholder="The.Godfather.1972.English.1080p.BluRay.x264-GROUP"
                    onChange={(e) => {
                      check.reset();
                      setRelease(e.target.value);
                    }}
                  />
                )}
              </Field>
            </div>
            <div className={ui.actions}>
              <Button type="submit" busy={check.isPending} disabled={!release.trim() || !chosen}>
                Check
              </Button>
            </div>
          </form>
        )}
        <ErrorText error={check.error} />
        {r && (
          <Alert tone="info" icon="i" role="status">
            <p>{MATCH_TEXT[r.result] ?? r.result}</p>
            {r.item_title && <p>Library title: {r.item_title}</p>}
            {r.renamed && (
              <p>
                Becomes: <code>{r.renamed}</code>
                {r.rewrite === "on"
                  ? ""
                  : r.rewrite === "log"
                    ? " (only recorded: this instance is set to only record)"
                    : " (this instance leaves names alone)"}
              </p>
            )}
            {r.reason && <p>Because {SKIP_REASON[r.reason] ?? r.reason}.</p>}
          </Alert>
        )}
      </div>
    </Card>
  );
}

const STATUSES = ["resolved", "gap", "ambiguous"];
const MAX_SEARCH = 100;

/** The list filters kept in the URL; a value the page does not know is dropped. */
function readFilter(p: URLSearchParams): ListFilter {
  const id = Number(p.get("instance"));
  const status = p.get("status") ?? "";
  return {
    instance: Number.isSafeInteger(id) && id > 0 ? String(id) : "",
    status: STATUSES.includes(status) ? status : "",
    text: (p.get("q") ?? "")
      .replace(/\p{Cc}/gu, "")
      .slice(0, MAX_SEARCH)
      .trim(),
  };
}

function Items() {
  const instances = useInstances();
  const [params, setParams] = useSearchParams();
  const filter = readFilter(params);
  const { instance, status, text } = filter;
  // The box shows the search as typed (and follows Back and Forward); the API gets it trimmed.
  const typed = (params.get("q") ?? "").replace(/\p{Cc}/gu, "").slice(0, MAX_SEARCH);
  const setParam = (key: "instance" | "status" | "q", v: string) =>
    setParams(
      (p) => {
        const next = new URLSearchParams(p);
        if (v) next.set(key, v);
        else next.delete(key);
        return next;
      },
      // A search replaces the entry, so Back does not step through every text typed.
      { replace: key === "q" },
    );
  const clearFilters = () =>
    setParams((p) => {
      const next = new URLSearchParams(p);
      for (const key of ["instance", "status", "q"]) next.delete(key);
      return next;
    });
  const [open, setOpen] = useState<TitleItem | null>(null);
  const list = useTitles(filter);
  const pages = list.data?.pages ?? [];
  // A sync between two pages can shift an item into the next one; show it once.
  const seen = new Set<number>();
  const rows = pages.flatMap((p) => p.items).filter((it) => !seen.has(it.id) && !!seen.add(it.id));
  const total = pages.at(-1)?.total ?? 0;
  const names = new Map(instances.data?.map((i) => [i.id, i.name]));
  // The previous filter's rows stay on screen while the new one loads.
  const searching = list.isPlaceholderData;
  return (
    <Card aria-label="Library titles">
      <div className={s.stack}>
        <h2 className={cx(ui.cardTitle, ui.flush)}>Library titles</h2>
        <div className={ui.toolbar} role="toolbar" aria-label="Filters">
          <SearchBox
            id="titles-search"
            className={s.searchFull}
            label="Search titles"
            placeholder="Search titles…"
            value={typed}
            onChange={(q) => setParam("q", q.trim() ? q.slice(0, MAX_SEARCH) : "")}
          />
          <label className={ui.inline}>
            <span>Instance</span>
            <InstanceSelect
              value={instance ? Number(instance) : null}
              onChange={(v) => setParam("instance", v === null ? "" : String(v))}
            />
          </label>
          <label className={ui.inline}>
            <span>Show</span>
            <Select value={status} onChange={(e) => setParam("status", e.target.value)}>
              <option value="">All</option>
              <option value="resolved">With a language title</option>
              <option value="gap">Without one</option>
              <option value="ambiguous">Sharing a title</option>
            </Select>
          </label>
        </div>
        {status === "ambiguous" && (
          <p className={cx(ui.hint, ui.flush)}>
            These share a title with another item of the same instance. A release of that name stays
            as it is unless its year or a search for one of them decides. Block the title on the one
            it does not belong to.
          </p>
        )}
        <p className={cx(ui.hint, ui.flush)} role="status">
          {searching
            ? "Searching…"
            : list.data
              ? `${plural(total, "title")} ${total === 1 ? "matches" : "match"}${
                  rows.length < total ? ` · ${formatCount(rows.length)} shown` : ""
                }`
              : ""}
        </p>
        {list.isPending && <Loading />}
        {/* A failed "Load more" keeps what is loaded and says so at the button. */}
        {list.isError && !list.isFetchNextPageError && (
          <ErrorState
            stale={!!list.data}
            title="Could not load the titles"
            error={list.error}
            onRetry={() => void list.refetch()}
          />
        )}
        {list.data &&
          rows.length === 0 &&
          (instance || status || text ? (
            <NoMatches onClear={clearFilters} />
          ) : (
            <EmptyState title="No titles yet">
              Titles appear after an instance has synced its library.
            </EmptyState>
          ))}
        {rows.length > 0 && (
          <ul
            className={cx(ui.list, ui.divided, searching && s.dimmed)}
            aria-label="Items"
            aria-busy={searching || undefined}
          >
            {rows.map((it) => (
              <li key={it.id} className={cx(ui.row, s.item)}>
                <span className={ui.rowMain}>
                  <span className={ui.rowTitle}>
                    {it.title}
                    {it.year ? ` (${it.year})` : ""}
                  </span>
                  <span className={ui.rowMeta}>
                    <Chip tone={it.status === "resolved" ? "ok" : "neutral"}>
                      {it.status === "resolved"
                        ? plural(it.alias_count, "language title")
                        : "No language title"}
                    </Chip>
                    {it.best_title && <span>{it.best_title}</span>}
                    <InstanceLink id={it.instance_id} names={names} />
                  </span>
                </span>
                <Button onClick={() => setOpen(it)} aria-label={`Titles of ${it.title}`}>
                  Titles
                </Button>
              </li>
            ))}
          </ul>
        )}
        <LoadMore query={list} shown={formatCount(rows.length)} total={formatCount(total)} />
      </div>
      {open && <AliasesDialog item={open} onClose={() => setOpen(null)} />}
    </Card>
  );
}

const STAT_RANGES = [
  { value: 7, label: "7 days" },
  { value: 30, label: "30 days" },
  { value: 90, label: "90 days" },
];

type StatTotals = Omit<TitleStat, "day" | "instance_id">;
const NO_STATS: StatTotals = {
  expanded: 0,
  extra_queries: 0,
  renamed: 0,
  would_rename: 0,
  ambiguous: 0,
};

function add(a: StatTotals, b: StatTotals): StatTotals {
  return {
    expanded: a.expanded + b.expanded,
    extra_queries: a.extra_queries + b.extra_queries,
    renamed: a.renamed + b.renamed,
    would_rename: a.would_rename + b.would_rename,
    ambiguous: a.ambiguous + b.ambiguous,
  };
}

function Activity() {
  const [days, setDays] = useState(30);
  const stats = useTitleStats(days);
  const instances = useInstances();
  const names = new Map(instances.data?.map((i) => [i.id, i.name]));
  const perInstance = new Map<number, StatTotals>();
  for (const d of stats.data ?? []) {
    perInstance.set(d.instance_id, add(perInstance.get(d.instance_id) ?? NO_STATS, d));
  }
  const rows = [...perInstance].sort((a, b) => a[0] - b[0]);
  return (
    <Card aria-label="Title activity">
      <div className={s.stack}>
        {/* Flush: the stack's gap already spaces the header from the hint below it. */}
        <div className={cx(ui.cardHeader, ui.flush)}>
          <h2 className={cx(ui.cardTitle, ui.flush)}>Title activity</h2>
          <Segmented label="Period" options={STAT_RANGES} value={days} onChange={setDays} />
        </div>
        <p className={cx(ui.hint, ui.flush)}>
          What language titles added to the searches of each instance, and what they changed.
        </p>
        {stats.isPending && <Loading />}
        {stats.isError && (
          <ErrorState
            stale={!!stats.data}
            title="Could not load the activity"
            error={stats.error}
            onRetry={() => void stats.refetch()}
          />
        )}
        {stats.data && rows.length === 0 && <EmptyState title="Nothing in this period" />}
        {rows.length > 0 && (
          <div className={ui.tableWrap}>
            <Table aria-label="Activity per instance">
              <thead>
                <tr>
                  <th scope="col">Instance</th>
                  <th scope="col" className={ui.num}>
                    Searches widened
                  </th>
                  <th scope="col" className={ui.num}>
                    Extra queries
                  </th>
                  <th scope="col" className={ui.num}>
                    Renamed
                  </th>
                  <th scope="col" className={ui.num}>
                    Would rename
                  </th>
                  <th scope="col" className={ui.num}>
                    Left, title shared
                  </th>
                </tr>
              </thead>
              <tbody>
                {rows.map(([id, t]) => (
                  <tr key={id}>
                    <td>
                      <InstanceLink id={id} names={names} />
                    </td>
                    <td className={ui.num}>{formatCount(t.expanded)}</td>
                    <td className={ui.num}>{formatCount(t.extra_queries)}</td>
                    <td className={ui.num}>{formatCount(t.renamed)}</td>
                    <td className={ui.num}>{formatCount(t.would_rename)}</td>
                    <td className={ui.num}>{formatCount(t.ambiguous)}</td>
                  </tr>
                ))}
              </tbody>
            </Table>
          </div>
        )}
      </div>
    </Card>
  );
}

function Report() {
  const renames = useRenames();
  const instances = useInstances();
  const names = new Map(instances.data?.map((i) => [i.id, i.name]));
  return (
    <Card aria-label="Recent renames">
      <div className={s.stack}>
        <h2 className={cx(ui.cardTitle, ui.flush)}>Recent renames</h2>
        <p className={ui.hint}>
          The last releases a language title matched. “Would rename” is what an instance set to only
          record noted; nothing was changed.
        </p>
        {renames.isPending && <Loading />}
        {renames.isError && (
          <ErrorState
            stale={!!renames.data}
            title="Could not load the renames"
            error={renames.error}
            onRetry={() => void renames.refetch()}
          />
        )}
        {renames.data?.length === 0 && <EmptyState title="No renames yet" />}
        {renames.data && renames.data.length > 0 && (
          <ul className={cx(ui.list, ui.divided)} aria-label="Renames">
            {renames.data.map((r, i) => (
              <li key={`${r.at}-${i}`} className={ui.row}>
                <span className={ui.rowMain}>
                  <span className={ui.rowMeta}>
                    <Chip tone={r.applied ? "ok" : "info"}>
                      {r.applied ? "Renamed" : "Would rename"}
                    </Chip>
                    <InstanceLink id={r.instance_id} names={names} />
                    <RelTime at={r.at} />
                  </span>
                  <code>{r.original}</code>
                  <code>→ {r.renamed}</code>
                </span>
              </li>
            ))}
          </ul>
        )}
      </div>
    </Card>
  );
}

export function TitlesPage() {
  return (
    <>
      <PageHeader
        crumbs={[{ label: "Smart indexing flow", to: "/smart-indexing" }]}
        title="Language titles"
        description="English and other titles of your library, so releases named by them are found and recognised."
      />
      <Sources />
      <Tester />
      <Items />
      <Activity />
      <Yield />
      <Report />
    </>
  );
}
