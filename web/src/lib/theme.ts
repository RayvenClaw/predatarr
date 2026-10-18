/** Theme preference: System follows prefers-color-scheme; Light/Dark set data-theme on <html>. */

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

export function applyTheme(pref: ThemePref): void {
  const root = document.documentElement;
  if (pref === "system") delete root.dataset.theme;
  else root.dataset.theme = pref;
}

export function saveTheme(pref: ThemePref): void {
  try {
    window.localStorage.setItem(KEY, pref);
  } catch {
    // Not persisted; the choice still applies to this page.
  }
  applyTheme(pref);
}
