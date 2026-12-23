import { RelatedPages } from "../../components/RelatedPages";
import { useInfiniteQuery, useMutation, useQuery } from "@tanstack/react-query";
import { Menu, MenuItem } from "../../components/Menu";
import { Segmented } from "../../components/RangePicker";
import { SearchBox } from "../../components/SearchBox";
import { memo, useEffect, useLayoutEffect, useReducer, useRef, useState } from "react";
import { Link, useSearchParams } from "react-router";
import { api, unwrap } from "../../api/client";
import { loadMore, type LogEntry } from "../../api/queries";
import {
  Alert,
  Button,
  Card,
  Chip,
  EmptyState,
  ErrorState,
  ErrorText,
  Loading,
  PageHeader,
  Select,
  ui,
  type Tone,
} from "../../components/ui";
import { useClock } from "../../lib/clock";
import { fetchFile, notTheFile, saveFile } from "../../lib/download";
import { onLiveLog, useLiveStatus } from "../../lib/events";
import { formatCount, levelAtLeast, LOG_LEVELS, NO_VALUE, plural } from "../../lib/format";
import s from "./Logs.module.css";

/** Lines kept in the browser; older ones drop off the top. */
export const LOG_CAP = 2000;
const INITIAL = 500;
const POLL_MS = 5_000;
/** The most lines one poll asks for; the server sends the newest of what came. */
const POLL_LIMIT = 1000;
/** How long live lines wait for the catch-up after an outage before going on without it. */
const CATCH_UP_MS = 10_000;
/** Pixels short of the bottom that still count as the bottom (zoom leaves fractions). */
const BOTTOM_SLACK = 8;

type Level = (typeof LOG_LEVELS)[number];

/** Append entries newer than the last one held, keeping at most `cap` lines. */
export function appendLogs(buf: LogEntry[], incoming: LogEntry[], cap = LOG_CAP): LogEntry[] {
  const last = buf[buf.length - 1]?.seq ?? -1;
  const fresh = incoming.filter((e) => e.seq > last).sort((a, b) => a.seq - b.seq);
  if (fresh.length === 0) return buf;
  const next = buf.concat(fresh);
  return next.length > cap ? next.slice(next.length - cap) : next;
}

/** The lines on screen and those held back while the reader is not following the tail. */
export interface Tail {
  /** On screen, oldest first. */
  shown: LogEntry[];
  /** Came while paused: the newest LOG_CAP of them, shown on resuming. */
  held: LogEntry[];
  /** How many lines came while paused, also those `held` had no room for. */
  unseen: number;
  following: boolean;
  /**
   * "Clear view" hides everything up to this seq until the page reloads, so neither source,
   * nor a new filter's first load, brings it back.
   */
  clearedAt: number;
  /**
   * The latest time a cleared line was written: a restarted server's lines below `clearedAt` come
   * later. Not the time of the line at `clearedAt` alone: a line is stamped before it is numbered,
   * so racing threads (or a clock stepped back) leave an older seq with a later time.
   */
  clearedTs: number;
  /** Why lines may be missing: the server restarted, or more came than a fetch returns. */
  gap: "restarted" | "skipped" | null;
}

export type TailAction =
  /** A filter's first load: it replaces what is shown. */
  | { type: "seed"; lines: LogEntry[] }
  /** `full`: the answer held as many lines as were asked for, so older ones may be cut off. */
  | { type: "add"; lines: LogEntry[]; full?: boolean }
  /**
   * The newest lines once more, fetched when the stream is back after an outage; `since` is the
   * newest seq held when they were asked for.
   */
  | { type: "catchUp"; lines: LogEntry[]; full: boolean; since: number }
  | { type: "follow"; on: boolean }
  | { type: "clear" };

export const EMPTY_TAIL: Tail = {
  shown: [],
  held: [],
  unseen: 0,
  following: true,
  clearedAt: -1,
  clearedTs: -1,
  gap: null,
};

const last = (t: Tail) => t.held[t.held.length - 1] ?? t.shown[t.shown.length - 1];
const newest = (t: Tail) => last(t)?.seq ?? -1;

/**
 * Whether `lines`, the newest the server has for the filter, come from a server that restarted
 * since `since`, the newest seq held when they were asked for. A restarted server numbers its
 * lines from 1 again: its newest line is older than `since`, or a seq held comes back as another
 * line, or a line at or below the cleared one was written after it. (The cleared mark outlives a
 * change of filter, and another filter's newest line may well be older; it was not written later.)
 */
function restarted(t: Tail, lines: LogEntry[], since: number): boolean {
  const top = lines[lines.length - 1];
  if (!top) return false;
  if (top.seq < since) return true;
  if (lines.some((e) => e.seq <= t.clearedAt && e.ts > t.clearedTs)) return true;
  const held = new Map([...t.shown, ...t.held].map((e) => [e.seq, e.ts]));
  return lines.some((e) => (held.get(e.seq) ?? e.ts) !== e.ts);
}

/**
 * While paused, new lines wait aside instead of pushing the ones being read off the top at the
 * cap; resuming shows them.
 */
export function tail(t: Tail, a: TailAction): Tail {
  switch (a.type) {
    case "seed": {
      const shown = appendLogs(
        [],
        a.lines.filter((e) => e.seq > t.clearedAt),
      );
      // An empty view has nothing to read, so it follows the tail (see "add").
      const following = t.following || shown.length === 0;
      return { ...t, shown, held: [], unseen: 0, following, gap: null };
    }
    case "add": {
      const after = Math.max(newest(t), t.clearedAt);
      const fresh = a.lines.filter((e) => e.seq > after);
      if (fresh.length === 0) return t;
      // A full answer holds the newest lines after `after`: it may have left some out.
      const gap = a.full && after >= 0 ? "skipped" : t.gap;
      // Paused over an empty view, the lines would wait behind "No log lines", and with no list
      // to scroll back to the bottom of, nothing would show them.
      if (t.following || t.shown.length === 0) {
        return { ...t, following: true, shown: appendLogs(t.shown, fresh), gap };
      }
      return { ...t, held: appendLogs(t.held, fresh), unseen: t.unseen + fresh.length, gap };
    }
    case "catchUp":
      if (!restarted(t, a.lines, a.since)) {
        // Only a full answer that does not reach back to what is held leaves lines out.
        const full = a.full && (a.lines[0]?.seq ?? 0) > a.since;
        return tail(t, { type: "add", lines: a.lines, full });
      }
      // The lines held, and the cleared mark, are from before the restart: `after` would hide
      // every new line.
      return {
        ...t,
        shown: appendLogs([], a.lines),
        held: [],
        unseen: 0,
        clearedAt: -1,
        clearedTs: -1,
        gap: "restarted",
      };
    case "follow":
      if (a.on === t.following) return t;
      return a.on
        ? { ...t, following: true, shown: appendLogs(t.shown, t.held), held: [], unseen: 0 }
        : { ...t, following: false };
    case "clear": {
      const top = last(t);
      const later = !!top && top.seq > t.clearedAt;
      return {
        ...t,
        shown: [],
        held: [],
        unseen: 0,
        following: true,
        clearedAt: later ? top.seq : t.clearedAt,
        clearedTs: later
          ? Math.max(t.clearedTs, ...t.shown.map((e) => e.ts), ...t.held.map((e) => e.ts))
          : t.clearedTs,
        gap: null,
      };
    }
  }
}

/**
 * The server's `q` filter (src/logs.rs) for live lines: a case-insensitive substring of the
 * message, the target or the fields as compact JSON.
 */
export function matchesQuery(e: LogEntry, q: string): boolean {
  if (!q) return true;
  const needle = q.toLowerCase();
  return (
    e.message.toLowerCase().includes(needle) ||
    e.target.toLowerCase().includes(needle) ||
    JSON.stringify(e.fields ?? {})
      .toLowerCase()
      .includes(needle)
  );
}

const LEVEL_TONE: Record<string, [Tone, string]> = {
  error: ["danger", "✕"],
  warn: ["warn", "!"],
  info: ["info", "•"],
  debug: ["neutral", "·"],
  trace: ["outline", "·"],
};

const timeFmt = new Intl.DateTimeFormat(undefined, {
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
});
/** Before the time of a line from another day: the ring holds days of lines on a quiet server. */
const dayFmt = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric" });
const exactFmt = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "medium" });

function Fields({ fields }: { fields: LogEntry["fields"] }) {
  const entries = Object.entries(fields ?? {});
  if (entries.length === 0) return null;
  return (
    <span className={s.fields}>
      {entries.map(([k, v]) => (
        <span key={k}>
          <span className={s.key}>{k}</span>={typeof v === "string" ? v : JSON.stringify(v)}
        </span>
      ))}
    </span>
  );
}

/**
 * One line, rendered once: the entry objects keep their identity in the buffer, so a new line
 * or a keystroke in the search leaves the up to 2000 others alone.
 */
const LogLine = memo(function LogLine({ e, today }: { e: LogEntry; today: string }) {
  const [tone, icon] = LEVEL_TONE[e.level] ?? ["neutral", "·"];
  const at = new Date(e.ts);
  // A safe integer can still lie past what a Date holds; such a line just has no time.
  const valid = !Number.isNaN(at.getTime());
  return (
    <li className={s.line}>
      {valid ? (
        <time className={s.time} dateTime={at.toISOString()} title={exactFmt.format(at)}>
          {at.toDateString() === today
            ? timeFmt.format(at)
            : `${dayFmt.format(at)} ${timeFmt.format(at)}`}
        </time>
      ) : (
        <span className={s.time}>{NO_VALUE}</span>
      )}
      <Chip tone={tone} icon={icon}>
        {e.level.toUpperCase()}
      </Chip>
      <span className={s.target}>{e.target}</span>
      <span className={s.message}>{e.message}</span>
      <Fields fields={e.fields} />
    </li>
  );
});

/**
 * Holds a list of lines at its end while `on`. A line takes its real height only near the view
 * (content-visibility), which moves the end, as a turned phone does: it is sought again whenever a
 * height changes. The second answer is for the list's scroll event: whether it stays held there.
 */
function useEnd(on: boolean, lines: unknown) {
  const ref = useRef<HTMLDivElement>(null);
  /** Where the held list was last seen; null once the reader has left its end. */
  const held = useRef<number | null>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!on || !el) return;
    const seek = () => {
      el.scrollTop = el.scrollHeight;
      held.current = el.scrollTop;
    };
    seek();
    const sizes = new ResizeObserver(() => {
      if (held.current !== null) seek();
    });
    for (const box of [el, ...el.children]) sizes.observe(box);
    return () => sizes.disconnect();
  }, [on, lines]);
  const stays = () => {
    const el = ref.current;
    if (!el) return false;
    const atEnd = el.scrollHeight - el.scrollTop - el.clientHeight <= BOTTOM_SLACK;
    // A line that grows moves the end away from the list; only a reader moves the list up from it.
    // Noted here, not with the next render: lines growing meanwhile would pull the reader back.
    const left = !atEnd && (held.current === null || el.scrollTop < held.current);
    held.current = left ? null : el.scrollTop;
    return !left;
  };
  return [ref, stays] as const;
}

function parseLevel(v: string | null): Level {
  return LOG_LEVELS.find((l) => l === v) ?? "info";
}

/** Rows one page of the kept lines asks for. */
const STORED_PAGE = 200;

/** The level, search and source the URL holds, and a setter that drops a default. */
function useLogParams() {
  const [params, setParams] = useSearchParams();
  const setParam = (k: string, v: string, def: string) =>
    setParams(
      (p) => {
        const next = new URLSearchParams(p);
        if (v && v !== def) next.set(k, v);
        else next.delete(k);
        return next;
      },
      { replace: k === "q" },
    );
  return {
    params,
    level: parseLevel(params.get("level")),
    // The server trims the search (src/logs.rs); live lines must be matched the same way.
    q: (params.get("q") ?? "").trim().slice(0, 200),
    stored: params.get("source") === "stored",
    setParam,
  };
}

function storedSearch(params: URLSearchParams): string {
  const next = new URLSearchParams(params);
  next.set("source", "stored");
  return next.toString();
}

/** The database keeps warnings and errors only. */
const storedLevel = (level: Level) => (level === "error" ? "error" : "warn");

const SOURCES = [
  { value: "live", label: "Live" },
  { value: "stored", label: "Kept across restarts" },
] as const;

function SourceSwitch({ stored, onChange }: { stored: boolean; onChange: (v: string) => void }) {
  return (
    <Segmented
      label="Lines"
      options={SOURCES}
      value={stored ? "stored" : "live"}
      onChange={onChange}
    />
  );
}

/** A log file is fetched before it is saved, so an error (an expired session) shows here. */
function Downloads({ level, q, stored }: { level: Level; q: string; stored: boolean }) {
  const search: Record<string, string> = q ? { q } : {};
  const download = useMutation({
    mutationFn: async (source: "memory" | "stored") => {
      const params = new URLSearchParams(
        source === "stored"
          ? { source, level: storedLevel(level), ...search }
          : { level, ...search },
      );
      const file = await fetchFile(`api/v1/logs/download?${params}`);
      if (!/^(application\/x-ndjson|text\/plain)/.test(file.type)) throw notTheFile("a log file");
      saveFile(file.blob, file.name ?? "predatarr-logs.ndjson");
    },
  });
  // The live view has two files to offer, so they share one menu; the stored view has one.
  return (
    <>
      {stored ? (
        <Button
          size="sm"
          variant="ghost"
          busy={download.isPending}
          onClick={() => download.mutate("stored")}
        >
          Download
        </Button>
      ) : (
        <Menu
          align="end"
          button={{ size: "sm", variant: "ghost", busy: download.isPending, children: "Download" }}
        >
          <MenuItem onSelect={() => download.mutate("memory")}>The lines shown here</MenuItem>
          <MenuItem onSelect={() => download.mutate("stored")}>Stored warnings</MenuItem>
        </Menu>
      )}
      <ErrorText error={download.error} />
    </>
  );
}

export function LogsPage() {
  const { stored } = useLogParams();
  return stored ? <StoredLogs /> : <LiveLogs />;
}

/** The warnings and errors the database keeps across restarts, newest last, older on request. */
function StoredLogs() {
  const { level, q, setParam } = useLogParams();
  const clearSearch = q ? (
    <Button onClick={() => setParam("q", "", "")}>Clear search</Button>
  ) : undefined;
  const min = storedLevel(level);
  const list = useInfiniteQuery({
    queryKey: ["logs", "stored", min, q],
    queryFn: ({ pageParam, signal }) =>
      unwrap(
        api.GET("/api/v1/logs/stored", {
          params: {
            query: {
              level: min,
              limit: STORED_PAGE,
              ...(q ? { q } : {}),
              ...(pageParam ? { before: pageParam } : {}),
            },
          },
          signal,
        }),
      ),
    initialPageParam: 0,
    // Each page is oldest first: the next one ends before its first line.
    getNextPageParam: (last) => (last.length === STORED_PAGE ? last[0]?.seq : undefined),
  });
  const pages = list.data?.pages ?? [];
  const lines = [...pages].reverse().flat();
  // The newest lines are what one comes for: every search starts at its end, as the live view does,
  // until the reader leaves it.
  const filter = `${min} ${q}`;
  const [left, setLeft] = useState("");
  const [listRef, stays] = useEnd(left !== filter, list.data);
  const today = new Date(useClock()).toDateString();
  return (
    <div className={s.page}>
      <PageHeader
        title="Logs"
        description={`${plural(lines.length, "line")} · warnings and errors kept across restarts`}
      />
      <RelatedPages current="/logs" />
      <div className={ui.toolbar} role="toolbar" aria-label="Filters">
        <SourceSwitch stored onChange={(v) => setParam("source", v, "live")} />
        <SearchBox
          id="log-search"
          label="Search logs"
          placeholder="Search messages, targets and fields…"
          value={q}
          onChange={(v) => setParam("q", v.trim(), "")}
        />
        <label className={ui.inline}>
          <span>Level</span>
          <Select value={min} onChange={(e) => setParam("level", e.target.value, "info")}>
            <option value="error">Errors</option>
            <option value="warn">Warnings and up</option>
          </Select>
        </label>
        <div className={ui.toolbarEnd}>
          <Downloads level={level} q={q} stored />
        </div>
      </div>
      <Card className={s.card}>
        {list.isPending && <Loading label="Loading logs…" />}
        {list.isError && !list.isFetchNextPageError && (
          <ErrorState stale={!!list.data} error={list.error} onRetry={() => void list.refetch()} />
        )}
        {list.data && lines.length === 0 && (
          <EmptyState title="No log lines" action={clearSearch}>
            {q
              ? "Nothing matches this search."
              : min === "error"
                ? "No error is kept."
                : "No warning or error is kept."}
          </EmptyState>
        )}
        {lines.length > 0 && (
          <div
            ref={listRef}
            className={s.list}
            role="log"
            aria-label="Log lines"
            aria-live="off"
            tabIndex={0}
            onScroll={() => setLeft(stays() ? "" : filter)}
          >
            {list.hasNextPage && (
              <div className={ui.loadMore}>
                <Button busy={list.isFetchingNextPage} onClick={() => void loadMore(list)}>
                  Load older lines
                </Button>
              </div>
            )}
            {list.isFetchNextPageError && <ErrorText error={list.error} />}
            <ol className={s.lines}>
              {lines.map((e) => (
                <LogLine key={e.seq} e={e} today={today} />
              ))}
            </ol>
          </div>
        )}
      </Card>
    </div>
  );
}

function LiveLogs() {
  const { params, level, q, setParam } = useLogParams();
  const clearSearch = q ? (
    <Button onClick={() => setParam("q", "", "")}>Clear search</Button>
  ) : undefined;
  const live = useLiveStatus();
  const [t, dispatch] = useReducer(tail, EMPTY_TAIL);
  const [listRef, stays] = useEnd(t.following, t.shown);

  const initial = useQuery({
    queryKey: ["logs", level, q],
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/logs", {
          params: { query: { level, limit: INITIAL, ...(q ? { q } : {}) } },
          signal,
        }),
      ),
    staleTime: Infinity,
    // A snapshot is good only while its filter is on screen: live lines extend just the
    // buffer, so a cached one would hide every line written since. Going back to a filter
    // loads it again.
    gcTime: 0,
    refetchOnMount: "always",
  });

  // A new filter starts a fresh buffer from the server's answer.
  const [seeded, setSeeded] = useState<unknown>(null);
  if (initial.data && seeded !== initial.data) {
    setSeeded(initial.data);
    dispatch({ type: "seed", lines: initial.data });
  }

  // Debug lines never travel over SSE, and without SSE nothing does: poll with `after`.
  const poll = !!initial.data && (level === "debug" || live !== "open");

  /** The tail as of the last commit, for requests that run between renders. */
  const taken = useRef(t);
  useEffect(() => {
    taken.current = t;
  }, [t]);
  /** A catch-up after an outage is in flight (see below). */
  const catching = useRef(false);

  /** The snapshot of the filter on screen is in the tail: live lines may join it. */
  const seededNow = useRef(false);
  useEffect(() => {
    seededNow.current = !!initial.data;
  }, [initial.data]);

  // Live lines from the shared SSE stream (it carries info and above). While polling, the poll
  // is the only source: an SSE line would move `after` past debug lines not fetched yet.
  // A burst is added once per frame, not line by line. A hidden tab gets no frames: it collects
  // its lines, at most the newest 2 × LOG_CAP, until it is shown again. It listens from the
  // moment the filter's snapshot is asked for: a line written while that answer travels is in
  // neither, and nothing would tell it was missing. Such lines wait for the snapshot, and the
  // tail keeps only what is newer than it.
  useEffect(() => {
    if (poll) return;
    let queue: LogEntry[] = [];
    let frame = 0;
    const flush = () => {
      // Newer than what the snapshot or the catch-up fetches: they wait for it.
      if (!seededNow.current || catching.current) {
        frame = requestAnimationFrame(flush);
        return;
      }
      frame = 0;
      const lines = queue;
      queue = [];
      dispatch({ type: "add", lines });
    };
    const off = onLiveLog((e) => {
      if (!levelAtLeast(e.level, level) || !matchesQuery(e, q)) return;
      queue.push(e);
      if (queue.length > 2 * LOG_CAP) queue = queue.slice(-LOG_CAP);
      if (!frame) frame = requestAnimationFrame(flush);
    });
    return () => {
      off();
      cancelAnimationFrame(frame);
    };
  }, [level, q, poll]);

  // Lines written while the stream was down may have come after the last poll, and a restarted
  // server numbers its lines from 1 again, below anything the poll would ask for. When the
  // stream is back, the newest lines are fetched once more.
  const wasOpen = useRef(live === "open");
  useEffect(() => {
    const reopened = live === "open" && !wasOpen.current;
    wasOpen.current = live === "open";
    if (!reopened || !initial.data) return;
    catching.current = true;
    const since = newest(taken.current);
    const ctl = new AbortController();
    // The live lines wait for it, so a request left hanging (a stalled server, a connection
    // left half-open by sleep) must not hold them back for good.
    const deadline = setTimeout(() => ctl.abort(), CATCH_UP_MS);
    unwrap(
      api.GET("/api/v1/logs", {
        params: { query: { level, limit: INITIAL, ...(q ? { q } : {}) } },
        signal: ctl.signal,
      }),
    )
      .then((lines) => dispatch({ type: "catchUp", lines, full: lines.length >= INITIAL, since }))
      // The tail goes on from the stream without it.
      .catch(() => {})
      .finally(() => {
        clearTimeout(deadline);
        catching.current = false;
      });
    return () => {
      clearTimeout(deadline);
      ctl.abort();
    };
  }, [live, initial.data, level, q]);

  useQuery({
    queryKey: ["logs", "poll", level, q],
    queryFn: async ({ signal }) => {
      const get = (query: { limit: number; after?: number }) =>
        unwrap(
          api.GET("/api/v1/logs", {
            params: { query: { level, ...(q ? { q } : {}), ...query } },
            signal,
          }),
        );
      // After the newest line taken in, shown or held, or the cleared one.
      const since = newest(taken.current);
      const from = Math.max(since, taken.current.clearedAt);
      const more = await get({ limit: POLL_LIMIT, ...(from >= 0 ? { after: from } : {}) });
      if (more.length > 0 || from < 0) {
        dispatch({ type: "add", lines: more, full: more.length >= POLL_LIMIT });
        return Date.now();
      }
      // Nothing after `from` is also all a restarted server would say, its lines numbered from
      // 1 again. Behind a proxy that breaks the stream no reopened stream catches up, so the
      // newest line is asked for: only after a restart does it bring the newest lines again.
      const [top] = await get({ limit: 1 });
      if (top && restarted(taken.current, [top], since)) {
        const lines = await get({ limit: INITIAL });
        dispatch({ type: "catchUp", lines, full: lines.length >= INITIAL, since });
      }
      return Date.now();
    },
    enabled: poll,
    refetchInterval: POLL_MS,
  });

  const buffer = t.shown;
  // Changes once a day, so every row renders again only then.
  const today = new Date(useClock()).toDateString();
  return (
    <div className={s.page}>
      <PageHeader
        title="Logs"
        description={
          <>
            {/* The count changes with every line: in a live region it would be read out each
                time. Only a change of mode is announced. */}
            {plural(buffer.length, "line")}
            {buffer.length >= LOG_CAP && ` (newest ${formatCount(LOG_CAP)} kept)`} ·{" "}
            <span role="status">
              {live === "open" && level !== "debug"
                ? "live"
                : `refreshing every ${POLL_MS / 1000} s`}
            </span>
          </>
        }
      />
      <RelatedPages current="/logs" />

      <div className={ui.toolbar} role="toolbar" aria-label="Filters">
        <SourceSwitch stored={false} onChange={(v) => setParam("source", v, "live")} />
        <SearchBox
          id="log-search"
          label="Search logs"
          placeholder="Search messages, targets and fields…"
          value={q}
          onChange={(v) => setParam("q", v.trim(), "")}
        />
        <label className={ui.inline}>
          <span>Level</span>
          <Select value={level} onChange={(e) => setParam("level", e.target.value, "info")}>
            <option value="error">Errors</option>
            <option value="warn">Warnings and up</option>
            <option value="info">Info and up</option>
            <option value="debug">Debug and up</option>
          </Select>
        </label>
        <div className={ui.toolbarEnd}>
          {/* The label names what a press does, so no aria-pressed: "Resume auto-scroll, pressed"
            would contradict itself, as on History's view switch. */}
          <Button size="sm" onClick={() => dispatch({ type: "follow", on: !t.following })}>
            {t.following
              ? "Pause auto-scroll"
              : `Resume auto-scroll${t.unseen ? ` (${formatCount(t.unseen)} new)` : ""}`}
          </Button>
          <Button size="sm" variant="ghost" onClick={() => dispatch({ type: "clear" })}>
            Clear view
          </Button>
          <Downloads level={level} q={q} stored={false} />
        </div>
      </div>

      {level === "debug" && (
        <p className={ui.hint}>
          The server records debug lines only when it runs with PREDATARR_LOG set to debug.
        </p>
      )}

      {/* In place before any notice, so the notice is announced; empty, it takes no room. */}
      <div role="status" className={t.gap ? undefined : "visually-hidden"}>
        {t.gap && (
          <Alert>
            {t.gap === "restarted" ? (
              <>
                The server restarted. Its lines from before the restart are gone, so they are no
                longer shown. Its warnings and errors are{" "}
                <Link to={{ search: `?${storedSearch(params)}` }}>kept across restarts</Link>.
              </>
            ) : (
              "More lines came at once than one refresh fetches; some before the newest are missing here."
            )}
          </Alert>
        )}
      </div>

      <Card className={s.card}>
        {initial.isPending && <Loading label="Loading logs…" />}
        {initial.isError && (
          <ErrorState error={initial.error} onRetry={() => void initial.refetch()} />
        )}
        {initial.data && buffer.length === 0 && (
          <EmptyState title="No log lines" action={clearSearch}>
            {q ? "Nothing matches this search." : "New lines appear here as they are written."}
          </EmptyState>
        )}
        {initial.data && buffer.length > 0 && (
          <div
            ref={listRef}
            className={s.list}
            role="log"
            aria-label="Log lines"
            aria-live="off"
            tabIndex={0}
            // Scrolling up to read stops following; scrolling back to the end resumes it.
            onScroll={() => dispatch({ type: "follow", on: stays() })}
          >
            <ol className={s.lines}>
              {buffer.map((e) => (
                <LogLine key={e.seq} e={e} today={today} />
              ))}
            </ol>
          </div>
        )}
      </Card>
    </div>
  );
}
