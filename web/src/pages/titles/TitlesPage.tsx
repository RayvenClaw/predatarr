import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { Link, useSearchParams } from "react-router";
import { api, unwrap } from "../../api/client";
import { loadMore, useInstances } from "../../api/queries";
import {
  Alert,
  Button,
  Card,
  Chip,
  EmptyState,
  ErrorState,
  ErrorText,
  Field,
  Loading,
  PageHeader,
  RelTime,
  Select,
  Tile,
  Tiles,
  ui,
  cx,
} from "../../components/ui";
import { formatCount, plural } from "../../lib/format";
import { useDebounced } from "../../lib/hooks";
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
  type ListFilter,
  type MatchResult,
  type TitleItem,
} from "./queries";
import s from "../indexers/Indexers.module.css";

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
          <ErrorState error={sources.error} onRetry={() => void sources.refetch()} />
        )}
        {d && (
          <>
            <Tiles label="Title counts" flat>
              <Tile label="Library items" value={formatCount(d.items)} />
              <Tile label="With an alternative title" value={formatCount(d.resolved)} />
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
                    disabled={src.running || refresh.isPending}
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
                  <Select {...p} value={chosen} onChange={(e) => setInstance(e.target.value)}>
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
                    placeholder="Der.Pate.1972.German.DL.1080p.BluRay.x264-GROUP"
                    onChange={(e) => setRelease(e.target.value)}
                  />
                )}
              </Field>
            </div>
            <div className={s.actions}>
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
            {r.item_title && <p>Library item: {r.item_title}</p>}
            {r.renamed && (
              <p>
                Becomes: <code>{r.renamed}</code>
                {r.rewrite === "on"
                  ? ""
                  : r.rewrite === "log"
                    ? " (only recorded, this instance is in look-only mode)"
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

const STATUSES = ["resolved", "gap"];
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

/**
 * The search box. Typed text reaches the URL once it settles, and the box follows the URL when
 * Back or Forward changes it.
 */
function Search({ value, onChange }: { value: string; onChange: (q: string) => void }) {
  const [text, setText] = useState(value);
  const [synced, setSynced] = useState(value);
  const settled = useDebounced(text.trim(), 300);
  if (value !== synced) {
    setSynced(value);
    if (value !== settled) setText(value);
  }
  useEffect(() => {
    if (settled !== synced) onChange(settled);
    // Only a settled new value goes to the URL.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [settled]);
  return (
    <Field label="Search">
      {(p) => (
        <input
          {...p}
          className={ui.input}
          type="search"
          placeholder="Search titles…"
          value={text}
          maxLength={MAX_SEARCH}
          data-page-search
          onChange={(e) => setText(e.target.value)}
        />
      )}
    </Field>
  );
}

function Items() {
  const instances = useInstances();
  const [params, setParams] = useSearchParams();
  const filter = readFilter(params);
  const { instance, status, text } = filter;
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
        <div className={s.two}>
          <Field label="Instance">
            {(p) => (
              <Select
                {...p}
                value={instance}
                onChange={(e) => setParam("instance", e.target.value)}
              >
                <option value="">Every instance</option>
                {instances.data?.map((i) => (
                  <option key={i.id} value={i.id}>
                    {i.name}
                  </option>
                ))}
              </Select>
            )}
          </Field>
          <Field label="Show">
            {(p) => (
              <Select {...p} value={status} onChange={(e) => setParam("status", e.target.value)}>
                <option value="">All</option>
                <option value="resolved">With an alternative title</option>
                <option value="gap">Without one</option>
              </Select>
            )}
          </Field>
          <Search value={text} onChange={(q) => setParam("q", q)} />
        </div>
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
        {/* A failed "Show more" keeps what is loaded and says so at the button. */}
        {list.isError && !list.isFetchNextPageError && (
          <ErrorState error={list.error} onRetry={() => void list.refetch()} />
        )}
        {list.data &&
          rows.length === 0 &&
          (instance || status || text ? (
            <EmptyState
              title="Nothing matches"
              action={<Button onClick={clearFilters}>Clear filters</Button>}
            >
              Try another search or filter.
            </EmptyState>
          ) : (
            <EmptyState title="Nothing here">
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
              <li key={it.id} className={ui.row}>
                <span className={ui.rowMain}>
                  <span className={ui.rowTitle}>
                    {it.title}
                    {it.year ? ` (${it.year})` : ""}
                  </span>
                  <span className={ui.rowMeta}>
                    <Chip tone={it.status === "resolved" ? "ok" : "neutral"}>
                      {it.status === "resolved"
                        ? plural(it.alias_count, "alternative title")
                        : "No alternative title"}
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
        {list.hasNextPage && (
          <div className={s.actions}>
            <Button busy={list.isFetchingNextPage} onClick={() => void loadMore(list)}>
              Show more ({formatCount(rows.length)} of {formatCount(total)})
            </Button>
          </div>
        )}
        {list.isFetchNextPageError && <ErrorText error={list.error} />}
      </div>
      {open && <AliasesDialog item={open} onClose={() => setOpen(null)} />}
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
          The last releases a German title matched. “Would rename” is what an instance in look-only
          mode recorded; nothing was changed.
        </p>
        {renames.isPending && <Loading />}
        {renames.isError && (
          <ErrorState error={renames.error} onRetry={() => void renames.refetch()} />
        )}
        {renames.data?.length === 0 && <p className={ui.muted}>Nothing yet.</p>}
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
        description="German and other titles of your library, so releases named by them are found and recognised."
      />
      <Sources />
      <Tester />
      <Items />
      <Report />
    </>
  );
}
