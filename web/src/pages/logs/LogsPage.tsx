import { useQuery } from "@tanstack/react-query";
import { useEffect, useLayoutEffect, useRef, useState, type UIEvent } from "react";
import { useSearchParams } from "react-router";
import { api, unwrap } from "../../api/client";
import type { LogEntry } from "../../api/queries";
import {
  Button,
  Card,
  Chip,
  EmptyState,
  ErrorState,
  Loading,
  PageHeader,
  Select,
  ui,
  type Tone,
} from "../../components/ui";
import { onLiveLog, useLiveStatus } from "../../lib/events";
import { levelAtLeast, LOG_LEVELS } from "../../lib/format";
import { useDebounced } from "../../lib/hooks";
import s from "./Logs.module.css";

/** Lines kept in the browser; older ones drop off the top. */
export const LOG_CAP = 2000;
const INITIAL = 500;
const POLL_MS = 5_000;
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

function parseLevel(v: string | null): Level {
  return LOG_LEVELS.find((l) => l === v) ?? "info";
}

export function LogsPage() {
  const [params, setParams] = useSearchParams();
  const level = parseLevel(params.get("level"));
  const q = (params.get("q") ?? "").slice(0, 200);
  const live = useLiveStatus();
  const [text, setText] = useState(q);
  const debounced = useDebounced(text, 300);
  // Follow the URL (back/forward, the sidebar link) without clobbering text typed since the
  // last settled search.
  const [syncedQ, setSyncedQ] = useState(q);
  if (q !== syncedQ) {
    setSyncedQ(q);
    if (q !== debounced.trim()) setText(q);
  }
  const [buffer, setBuffer] = useState<LogEntry[]>([]);
  const [following, setFollowing] = useState(true);
  const [unseen, setUnseen] = useState(0);
  const listRef = useRef<HTMLOListElement>(null);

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

  useEffect(() => {
    if (debounced.trim() !== q) setParam("q", debounced.trim(), "");
    // Only a settled search goes to the URL.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [debounced]);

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

  // "Clear view" hides everything up to this seq until the page reloads, so neither source,
  // nor a new filter's first load, brings it back.
  const [clearedAt, setClearedAt] = useState(-1);
  const uncleared = (entries: LogEntry[]) => entries.filter((e) => e.seq > clearedAt);

  // A new filter starts a fresh buffer from the server's answer.
  const [seeded, setSeeded] = useState<unknown>(null);
  if (initial.data && seeded !== initial.data) {
    setSeeded(initial.data);
    setBuffer(appendLogs([], uncleared(initial.data)));
    setUnseen(0);
  }

  const add = (entries: LogEntry[]) =>
    setBuffer((b) => {
      const next = appendLogs(b, uncleared(entries));
      if (next !== b && !following)
        setUnseen((n) => n + (next.length - b.length || entries.length));
      return next;
    });

  // Debug lines never travel over SSE, and without SSE nothing does: poll with `after`.
  const poll = !!initial.data && (level === "debug" || live !== "open");

  // Live lines from the shared SSE stream (it carries info and above). While polling, the poll
  // is the only source: an SSE line would move `after` past debug lines not fetched yet.
  useEffect(() => {
    if (!initial.data || poll) return;
    return onLiveLog((e) => {
      if (levelAtLeast(e.level, level) && matchesQuery(e, q)) add([e]);
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [initial.data, level, q, following, poll, clearedAt]);

  const lastSeq = useRef<number | undefined>(undefined);
  useEffect(() => {
    lastSeq.current = buffer[buffer.length - 1]?.seq;
  }, [buffer]);
  useQuery({
    queryKey: ["logs", "poll", level, q],
    queryFn: async ({ signal }) => {
      const after = lastSeq.current ?? (clearedAt >= 0 ? clearedAt : undefined);
      const more = await unwrap(
        api.GET("/api/v1/logs", {
          params: {
            query: { level, limit: 1000, ...(q ? { q } : {}), ...(after != null ? { after } : {}) },
          },
          signal,
        }),
      );
      add(more);
      return Date.now();
    },
    enabled: poll,
    refetchInterval: POLL_MS,
  });

  useLayoutEffect(() => {
    const el = listRef.current;
    if (following && el) el.scrollTop = el.scrollHeight;
  }, [buffer, following]);

  // Scrolling up to read stops following; scrolling back to the bottom resumes it.
  const onScroll = (e: UIEvent<HTMLOListElement>) => {
    const el = e.currentTarget;
    const atBottom = el.scrollHeight - el.scrollTop - el.clientHeight <= BOTTOM_SLACK;
    if (atBottom === following) return;
    setFollowing(atBottom);
    setUnseen(0);
  };

  return (
    <div className={s.page}>
      <PageHeader
        title="Logs"
        description={
          <span role="status">
            {buffer.length} {buffer.length === 1 ? "line" : "lines"}
            {buffer.length >= LOG_CAP && ` (newest ${LOG_CAP} kept)`} ·{" "}
            {live === "open" && level !== "debug" ? "live" : `refreshing every ${POLL_MS / 1000} s`}
          </span>
        }
      />

      <div className={ui.toolbar} role="toolbar" aria-label="Log filters">
        <label className={ui.inline}>
          <span>Level</span>
          <Select value={level} onChange={(e) => setParam("level", e.target.value, "info")}>
            <option value="error">Errors</option>
            <option value="warn">Warnings and up</option>
            <option value="info">Info and up</option>
            <option value="debug">Debug and up</option>
          </Select>
        </label>
        <div className={ui.search}>
          <label htmlFor="log-search" className="visually-hidden">
            Search logs
          </label>
          <input
            id="log-search"
            data-page-search
            className={ui.input}
            type="search"
            placeholder="Search messages…"
            maxLength={200}
            value={text}
            onChange={(e) => setText(e.target.value)}
          />
        </div>
        <Button
          size="sm"
          aria-pressed={!following}
          onClick={() => {
            setFollowing((f) => !f);
            setUnseen(0);
          }}
        >
          {following
            ? "Pause auto-scroll"
            : `Resume auto-scroll${unseen ? ` (${unseen} new)` : ""}`}
        </Button>
        <Button
          size="sm"
          variant="ghost"
          onClick={() => {
            setClearedAt(Math.max(clearedAt, buffer[buffer.length - 1]?.seq ?? -1));
            setBuffer([]);
            setUnseen(0);
          }}
        >
          Clear view
        </Button>
      </div>

      <Card className={s.card}>
        {initial.isPending && <Loading label="Loading logs…" />}
        {initial.isError && (
          <ErrorState error={initial.error} onRetry={() => void initial.refetch()} />
        )}
        {initial.data && buffer.length === 0 && (
          <EmptyState title="No log lines">
            {q ? "Nothing matches this search." : "New lines appear here as they are written."}
          </EmptyState>
        )}
        {buffer.length > 0 && (
          <ol
            ref={listRef}
            className={s.list}
            role="log"
            aria-label="Log lines"
            aria-live="off"
            tabIndex={0}
            onScroll={onScroll}
          >
            {buffer.map((e) => {
              const [tone, icon] = LEVEL_TONE[e.level] ?? ["neutral", "·"];
              return (
                <li key={e.seq} className={s.line}>
                  <time className={s.time} dateTime={new Date(e.ts).toISOString()}>
                    {timeFmt.format(new Date(e.ts))}
                  </time>
                  <Chip tone={tone} icon={icon}>
                    {e.level.toUpperCase()}
                  </Chip>
                  <span className={s.target}>{e.target}</span>
                  <span className={s.message}>{e.message}</span>
                  <Fields fields={e.fields} />
                </li>
              );
            })}
          </ol>
        )}
      </Card>
    </div>
  );
}
