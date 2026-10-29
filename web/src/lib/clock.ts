import { useSyncExternalStore } from "react";

/**
 * One clock for every relative time on screen ("3 minutes ago", "retrying in 2 minutes"). Each
 * component that tells time from it re-renders on its tick by itself, so a memoized row or card
 * moves on while its data stays the same, and nothing else re-renders for it. It ticks every
 * 30 s while the tab is shown, at once when it is shown again, and not at all with no reader.
 */
const TICK_MS = 30_000;

let now = Date.now();
const listeners = new Set<() => void>();
let timer: ReturnType<typeof setInterval> | undefined;

function tick() {
  if (document.hidden) return;
  now = Date.now();
  for (const l of listeners) l();
}

function subscribe(listener: () => void) {
  if (listeners.size === 0) {
    // A clock that sat idle starts from the real time, not from when it last ran.
    now = Date.now();
    timer = setInterval(tick, TICK_MS);
    document.addEventListener("visibilitychange", tick);
  }
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
    if (listeners.size > 0) return;
    clearInterval(timer);
    document.removeEventListener("visibilitychange", tick);
  };
}

/** The time in ms, renewed on the shared clock. */
export function useClock(): number {
  return useSyncExternalStore(subscribe, () => now);
}
