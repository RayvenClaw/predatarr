// Applies a Light or Dark choice before the page first paints, so it does not flash the system
// theme while the app bundle loads. A same-origin file because the CSP forbids inline scripts.
// Keep the key and values in step with src/lib/theme.ts.
try {
  const theme = localStorage.getItem("predatarr.theme");
  if (theme === "light" || theme === "dark") document.documentElement.dataset.theme = theme;
} catch {
  // Storage blocked (private mode, sandbox): the system theme applies.
}
// Density, the same way (src/lib/density.ts): a saved Compact applies before the first paint.
try {
  if (localStorage.getItem("predatarr.density") === "compact")
    document.documentElement.dataset.density = "compact";
} catch {
  // Storage blocked: comfortable.
}
