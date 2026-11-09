/**
 * Where a stream came from in the manual search: the search's id and the row it plays, plus the
 * rows already tried for the same film or episode ("Try another copy", docs/specs/streaming.md
 * §42). Kept for the tab only, numbers and ids, never a name.
 */
import { STREAM_ORIGIN_KEY } from "../../lib/traces";

export type Origin = { search: string; row: number; tried: number[] };

/** Streams remembered at most: the oldest goes first. */
const MAX_STREAMS = 20;
/** Rows tried at most; the server takes no more. */
export const MAX_TRIED = 64;

const isRow = (v: unknown): v is number =>
  Number.isInteger(v) && (v as number) >= 0 && (v as number) < 2 ** 32;
const isId = (v: unknown): v is string => typeof v === "string" && /^[0-9a-zA-Z]{1,128}$/.test(v);

function origin(v: unknown): Origin | null {
  if (typeof v !== "object" || v === null) return null;
  const o = v as Record<string, unknown>;
  if (typeof o.search !== "string" || !/^[0-9a-f]{32}$/.test(o.search) || !isRow(o.row))
    return null;
  if (!Array.isArray(o.tried) || o.tried.length > MAX_TRIED || !o.tried.every(isRow)) return null;
  return { search: o.search, row: o.row, tried: o.tried };
}

function all(): [string, Origin][] {
  try {
    const raw: unknown = JSON.parse(sessionStorage.getItem(STREAM_ORIGIN_KEY) ?? "[]");
    if (!Array.isArray(raw)) return [];
    return raw.flatMap((e: unknown) => {
      if (!Array.isArray(e) || !isId(e[0])) return [];
      const o = origin(e[1]);
      return o ? [[e[0], o] as [string, Origin]] : [];
    });
  } catch {
    return [];
  }
}

export function loadOrigin(stream: string): Origin | null {
  return all().find(([id]) => id === stream)?.[1] ?? null;
}

export function saveOrigin(stream: string, o: Origin): void {
  if (!isId(stream) || !origin(o)) return;
  const rest = all().filter(([id]) => id !== stream);
  const next = [...rest, [stream, { ...o, tried: o.tried.slice(-MAX_TRIED) }] as const].slice(
    -MAX_STREAMS,
  );
  try {
    sessionStorage.setItem(STREAM_ORIGIN_KEY, JSON.stringify(next));
  } catch {
    // Not kept: the button just does not show.
  }
}

/** The origin of the stream a "Try another copy" started: the old row joins the tried ones. */
export const movedOn = (from: Origin, row: number): Origin => ({
  search: from.search,
  row,
  tried: [...from.tried.filter((r) => r !== from.row), from.row].slice(-MAX_TRIED),
});
