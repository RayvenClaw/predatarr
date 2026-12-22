import { useEffect, useState } from "react";

/** `value`, updated only after it has been stable for `ms`. */
export function useDebounced<T>(value: T, ms: number): T {
  const [debounced, setDebounced] = useState(value);
  useEffect(() => {
    const t = setTimeout(() => setDebounced(value), ms);
    return () => clearTimeout(t);
  }, [value, ms]);
  return debounced;
}

/**
 * The phone layout, in either orientation: a narrow window, or a touch screen too low for the
 * sidebar (a phone on its side). The stylesheets repeat this condition word for word.
 */
export const PHONE = "(max-width: 767px), (max-height: 500px) and (pointer: coarse)";

/** Whether a media query matches, kept current. */
export function useMediaQuery(query: string): boolean {
  const [matches, setMatches] = useState(() => window.matchMedia(query).matches);
  useEffect(() => {
    const mql = window.matchMedia(query);
    const onChange = () => setMatches(mql.matches);
    mql.addEventListener("change", onChange);
    return () => mql.removeEventListener("change", onChange);
  }, [query]);
  return matches;
}

export const LEAVE_MESSAGE = "Leave without saving? Your changes will be lost.";

/** How many mounted forms hold unsaved changes. */
let dirtyGuards = 0;

/** Whether a mounted form holds unsaved changes: the app's leave prompt asks before navigating. */
export const guarding = () => dirtyGuards > 0;

/** Asks the mounted leave prompt; set while one is mounted. */
let prompt: ((go: () => void) => void) | null = null;

/** The app's leave prompt registers itself here (one per app). */
export function setLeavePrompt(ask: ((go: () => void) => void) | null) {
  prompt = ask;
}

/** The router's index of a history entry (React Router keeps it in `history.state.idx`). */
const entryIndex = (state: unknown): number | null => {
  const idx = (state as { idx?: unknown } | null)?.idx;
  return typeof idx === "number" ? idx : null;
};

/** The index of the entry the router shows; the leave prompt updates it on every navigation. */
let shown: number | null = null;

export function noteEntry() {
  shown = entryIndex(window.history.state);
}

let backGuard = false;

/**
 * Holds Back and Forward while a form has unsaved changes, before the router sees them: the
 * browser is stepped back to the entry it left, the leave prompt asks, and on Leave the step is
 * replayed for the router. It must be installed before the router mounts, since the browser runs
 * a window's `popstate` listeners in the order they were added (whatever their capture flag;
 * measured in Chromium): first come, first to stop it. Our own steps are told by the entry they
 * land on, not by order: a quick Leave can come before the undo has landed, and its replay then
 * waits for it.
 */
export function installBackGuard() {
  if (backGuard) return;
  backGuard = true;
  let undoTo: number | null = null;
  let replayTo: number | null = null;
  let leaveAfterUndo: number | null = null;
  window.addEventListener("popstate", (e) => {
    const at = entryIndex(e.state);
    if (undoTo !== null && at === undoTo) {
      undoTo = null;
      e.stopImmediatePropagation();
      if (leaveAfterUndo !== null) {
        replayTo = leaveAfterUndo;
        leaveAfterUndo = null;
        window.history.go(replayTo - at);
      }
      return;
    }
    if (replayTo !== null && at === replayTo) {
      replayTo = null;
      return;
    }
    const from = shown;
    const ask = prompt;
    if (!ask || !guarding() || from === null || at === null || from === at) return;
    e.stopImmediatePropagation();
    undoTo = from;
    window.history.go(from - at);
    ask(() => {
      if (undoTo !== null) leaveAfterUndo = at;
      else {
        replayTo = at;
        window.history.go(at - from);
      }
    });
  });
}

/**
 * Runs `go` (a navigation the code itself starts, such as a quick jump) at once, or after the
 * user said yes in the leave prompt while a form holds unsaved changes.
 */
export function leaveThen(go: () => void) {
  if (guarding() && prompt) prompt(go);
  else go();
}

/**
 * While `dirty`, the leave prompt asks before a navigation drops it: a link, Back, a jump. For
 * unsaved input in a dialog (Modal's `dirty`) as well as on a page.
 */
export function useDirtyGuard(dirty: boolean) {
  useEffect(() => {
    if (!dirty) return;
    dirtyGuards++;
    return () => {
      dirtyGuards--;
    };
  }, [dirty]);
}

/** As useDirtyGuard, and closing or reloading the tab gets the browser's own prompt too. */
export function useLeaveGuard(dirty: boolean) {
  useDirtyGuard(dirty);
  useEffect(() => {
    if (!dirty) return;
    const onUnload = (e: BeforeUnloadEvent) => e.preventDefault();
    window.addEventListener("beforeunload", onUnload);
    return () => window.removeEventListener("beforeunload", onUnload);
  }, [dirty]);
}

/**
 * A form's draft of server data. While the draft is unedited it follows new data (a restore, a
 * save in another tab, a refetch), so a later save cannot write back what the server no longer
 * holds; once edited it is kept. `toDraft` must give plain JSON values.
 */
export function useServerDraft<S, D>(current: S, toDraft: (s: S) => D): [D, (d: D) => void] {
  const [state, setState] = useState(() => ({ base: current, draft: toDraft(current) }));
  let shown = state;
  if (state.base !== current) {
    const clean = JSON.stringify(state.draft) === JSON.stringify(toDraft(state.base));
    shown = { base: current, draft: clean ? toDraft(current) : state.draft };
    setState(shown);
  }
  return [shown.draft, (draft: D) => setState((s) => ({ ...s, draft }))];
}
