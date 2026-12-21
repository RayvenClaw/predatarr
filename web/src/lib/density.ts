/**
 * Density preference: Comfortable is the default; Compact trims row and card padding and the height
 * of controls for a pointer (a touch screen keeps its finger-sized targets). Sets `data-density` on
 * <html>; styles.css reads it. Kept apart from the theme, in the same shape.
 */
import { useSyncExternalStore } from "react";

export type DensityPref = "comfortable" | "compact";

const KEY = "predatarr.density";

export function loadDensity(): DensityPref {
  try {
    if (window.localStorage.getItem(KEY) === "compact") return "compact";
  } catch {
    // Storage blocked (private mode, sandbox): comfortable.
  }
  return "comfortable";
}

export function applyDensity(pref: DensityPref): void {
  const root = document.documentElement;
  if (pref === "compact") root.dataset.density = "compact";
  else delete root.dataset.density;
}

let current: DensityPref | undefined;
const listeners = new Set<() => void>();

function setCurrent(pref: DensityPref) {
  current = pref;
  applyDensity(pref);
  listeners.forEach((l) => l());
}

export function saveDensity(pref: DensityPref): void {
  try {
    window.localStorage.setItem(KEY, pref);
  } catch {
    // Not persisted; the choice still applies to this page.
  }
  setCurrent(pref);
}

function subscribe(onChange: () => void) {
  listeners.add(onChange);
  return () => {
    listeners.delete(onChange);
  };
}

/** The preference in effect, the same wherever it is shown. */
export function useDensityPref(): DensityPref {
  return useSyncExternalStore(subscribe, () => (current ??= loadDensity()));
}

/** Follows a choice made in another tab. */
export function followDensityChanges(): () => void {
  const onStorage = (e: StorageEvent) => {
    if (e.key === KEY || e.key === null) setCurrent(loadDensity());
  };
  window.addEventListener("storage", onStorage);
  return () => window.removeEventListener("storage", onStorage);
}
