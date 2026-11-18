/** Theme preference: System follows prefers-color-scheme; Light/Dark set data-theme on <html>. */
import { useSyncExternalStore } from "react";

export type ThemePref = "system" | "light" | "dark";

const KEY = "predatarr.theme";

export function loadTheme(): ThemePref {
  try {
    const v = window.localStorage.getItem(KEY);
    if (v === "light" || v === "dark" || v === "system") return v;
  } catch {
    // Storage blocked (private mode, sandbox): fall back to the system theme.
  }
  return "system";
}

/** The page background of each theme (--bg in styles.css): what a phone paints its status bar with. */
export const BAR_COLORS = { light: "#f6f7f9", dark: "#0f1115" };

export function applyTheme(pref: ThemePref): void {
  const root = document.documentElement;
  if (pref === "system") delete root.dataset.theme;
  else root.dataset.theme = pref;
  // The system choice is the media query on each tag in index.html; a manual one overrules both.
  document.querySelectorAll<HTMLMetaElement>('meta[name="theme-color"]').forEach((meta) => {
    const follows = meta.getAttribute("media")?.includes("dark") ? "dark" : "light";
    meta.setAttribute("content", BAR_COLORS[pref === "system" ? follows : pref]);
  });
}

/** The choice in effect here, which survives blocked storage; read on first use. */
let current: ThemePref | undefined;
const listeners = new Set<() => void>();

function setCurrent(pref: ThemePref) {
  current = pref;
  applyTheme(pref);
  listeners.forEach((l) => l());
}

export function saveTheme(pref: ThemePref): void {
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

/** The preference, the same in every theme menu (the sidebar's and the drawer's). */
export function useThemePref(): ThemePref {
  return useSyncExternalStore(subscribe, () => (current ??= loadTheme()));
}

/** Follows a choice made in another tab; the storage event fires only in the others. */
export function followThemeChanges(): () => void {
  const onStorage = (e: StorageEvent) => {
    // A null key: the other tab cleared the storage.
    if (e.key === KEY || e.key === null) setCurrent(loadTheme());
  };
  window.addEventListener("storage", onStorage);
  return () => window.removeEventListener("storage", onStorage);
}
