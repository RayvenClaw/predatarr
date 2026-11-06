/**
 * The picture shaders predatarr ships (docs/specs/streaming.md §41): names, sections and hints for
 * the player's shader menu, and the viewer's pick per release. Off unless the viewer picks one; the
 * files and the code that runs them load only then (`shaderEngine.ts`).
 */

export type PresetId =
  | "a4k-a"
  | "a4k-b"
  | "a4k-c"
  | "a4k-a-light"
  | "a4k-lines"
  | "fsr"
  | "cas"
  | "cas-strong"
  | "deband"
  | "deband-fsr";

/** The menu's sections: what kind of video a preset is for. */
export type Group = "anime" | "film" | "any";

export const GROUPS: readonly { id: Group; name: string }[] = [
  { id: "anime", name: "Anime" },
  { id: "film", name: "Films and series" },
  { id: "any", name: "Any video" },
];

export type Preset = { id: PresetId; name: string; group: Group; hint: string };

/** In menu order, a section's presets together. */
export const PRESETS: readonly Preset[] = [
  {
    id: "a4k-a",
    name: "Anime4K A",
    group: "anime",
    hint: "From 1080p: removes blur, ringing and aliasing, then upscales",
  },
  {
    id: "a4k-b",
    name: "Anime4K B",
    group: "anime",
    hint: "From 720p or soft sources: a gentler restore, then upscales",
  },
  {
    id: "a4k-c",
    name: "Anime4K C",
    group: "anime",
    hint: "Clean or grainy sources: upscales and denoises, no restore",
  },
  {
    id: "a4k-a-light",
    name: "Anime4K A (light)",
    group: "anime",
    hint: "Mode A with small networks, for phones and laptops",
  },
  { id: "a4k-lines", name: "Anime4K lines", group: "anime", hint: "Darker, thinner line art" },
  {
    id: "fsr",
    name: "FSR 1.0",
    group: "film",
    hint: "Sharper upscaling for 720p and 1080p on a bigger screen",
  },
  { id: "cas", name: "Sharpen", group: "film", hint: "Detail softened by compression" },
  { id: "cas-strong", name: "Sharpen (strong)", group: "film", hint: "More of it" },
  {
    id: "deband-fsr",
    name: "Deband + FSR 1.0",
    group: "film",
    hint: "Low-bitrate films on a bigger screen",
  },
  {
    id: "deband",
    name: "Deband",
    group: "any",
    hint: "Smooths colour bands in skies and dark scenes",
  },
];

export const OFF = "off";
export type Choice = PresetId | typeof OFF;

const isPreset = (v: unknown): v is PresetId => PRESETS.some((p) => p.id === v);

const KEY = "predatarr.watch.shader.v1";
const MAX_KEPT = 200;

function stored(): Map<string, PresetId> {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(KEY) ?? "{}");
    if (typeof v !== "object" || v === null || Array.isArray(v)) return new Map();
    return new Map(
      Object.entries(v).filter(
        (e): e is [string, PresetId] => typeof e[0] === "string" && isPreset(e[1]),
      ),
    );
  } catch {
    return new Map();
  }
}

/** The shader last picked for a release (its opaque resume key); off for any other. */
export const loadChoice = (release: string): Choice => stored().get(release) ?? OFF;

/** Remembers the pick for a release; off forgets it. The newest picks stay. */
export function saveChoice(release: string, choice: Choice) {
  const all = stored();
  all.delete(release);
  if (choice !== OFF && isPreset(choice)) all.set(release, choice);
  try {
    localStorage.setItem(KEY, JSON.stringify(Object.fromEntries([...all].slice(-MAX_KEPT))));
  } catch {
    // Storage full or blocked: the pick lasts until the page closes.
  }
}
