import { useEffect, useState } from "react";
import { useHref, useLocation } from "react-router";

/** `value`, updated only after it has been stable for `ms`. */
export function useDebounced<T>(value: T, ms: number): T {
  const [debounced, setDebounced] = useState(value);
  useEffect(() => {
    const t = setTimeout(() => setDebounced(value), ms);
    return () => clearTimeout(t);
  }, [value, ms]);
  return debounced;
}

/** Whether a media query matches, kept current. */
/** The phone layout: the same width as the stylesheets' `@media (max-width: 639px)`. */
export const NARROW = "(max-width: 639px)";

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

const LEAVE_MESSAGE = "Leave without saving? Your changes will be lost.";

/** How many mounted forms hold unsaved changes. */
let dirtyGuards = 0;

/** Clicks a guard has asked about: with two dirty forms on a page, one click asks once. */
const asked = new WeakSet<Event>();

/**
 * Whether to go on with leaving the page: nothing is unsaved, or the user said so. For navigation
 * that is not a link click (the quick-jump palette), which useLeaveGuard cannot intercept.
 */
export function confirmLeave(): boolean {
  return dirtyGuards === 0 || window.confirm(LEAVE_MESSAGE);
}

/**
 * While `dirty`, confirmLeave asks; links and the tab are left alone. For unsaved input in a
 * dialog (Modal's `dirty`): the page behind it is inert and the dialog asks before it closes
 * itself, but a quick jump would take it down with the page.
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

/**
 * While `dirty`, leaving asks first: closing or reloading the tab gets the browser's own prompt,
 * and a link to another page a confirmation. (The router cannot hold Back without a data router,
 * so Back still leaves.)
 */
export function useLeaveGuard(dirty: boolean) {
  useDirtyGuard(dirty);
  // This page's path as links spell it, base path included.
  const here = useHref(useLocation().pathname);
  useEffect(() => {
    if (!dirty) return;
    const onUnload = (e: BeforeUnloadEvent) => e.preventDefault();
    const onClick = (e: MouseEvent) => {
      if (e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
      const a = e.target instanceof Element ? e.target.closest("a[href]") : null;
      if (!(a instanceof HTMLAnchorElement) || a.target === "_blank") return;
      // A fragment (the skip link) stays in this document; its pathname says otherwise, as
      // <base href> resolves "#main" against the app's root.
      if (a.getAttribute("href")?.startsWith("#")) return;
      // Another site opens elsewhere; the same page (a tab, a dialog) keeps the form.
      if (a.origin !== window.location.origin || a.pathname === here) return;
      // Each guard listens on its own; the first answer stands for all of them.
      if (asked.has(e)) return;
      asked.add(e);
      if (!window.confirm(LEAVE_MESSAGE)) {
        e.preventDefault();
        e.stopPropagation();
      }
    };
    window.addEventListener("beforeunload", onUnload);
    // Capture: runs before the router's own click handler.
    document.addEventListener("click", onClick, true);
    return () => {
      window.removeEventListener("beforeunload", onUnload);
      document.removeEventListener("click", onClick, true);
    };
  }, [dirty, here]);
}
