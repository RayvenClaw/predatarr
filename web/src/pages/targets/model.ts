/** The editable form of a target (SPEC §4.1) and its conversion to/from the API definition. */
import type { Schemas } from "../../api/client";

export type TargetDef = Schemas["TargetDef"];
export type Mode = "any_of" | "all_of";
export type SubSource = Schemas["SubSource"];
export type Forced = Schemas["Forced"];
export type Sdh = Schemas["Sdh"];
export type UndeterminedAudio = Schemas["UndeterminedAudio"];

export const ORIGINAL = "$original";
export const MAX_ALTERNATIVES = 8;
export const MAX_LANGS = 16;
export const NAME_MAX = 64;
export const RESOLUTIONS = [480, 576, 720, 1080, 2160] as const;

export interface RuleModel {
  enabled: boolean;
  mode: Mode;
  langs: string[];
}

export interface SubsModel extends RuleModel {
  source: SubSource;
  forced: Forced;
  sdh: Sdh;
}

export interface AltModel {
  /** Stable React key; not sent to the server. */
  key: number;
  audio: RuleModel;
  subtitles: SubsModel;
}

export interface TargetModel {
  name: string;
  alternatives: AltModel[];
  useArrCutoff: boolean;
  minResolution: number | null;
  undeterminedAudio: UndeterminedAudio;
  /** Keep hunting until one of alternatives 1–N passes; `null`: any alternative is enough. */
  upgradeUntil: number | null;
}

let seq = 0;
const nextKey = () => ++seq;

export function emptyAlt(): AltModel {
  return {
    key: nextKey(),
    audio: { enabled: true, mode: "any_of", langs: [] },
    subtitles: {
      enabled: false,
      mode: "any_of",
      langs: [],
      source: "any",
      forced: "exclude",
      sdh: "include",
    },
  };
}

/** SPEC §4.1 example, offered as the starting point for a new target. */
export const GERMAN_HOUSEHOLD: TargetDef = {
  name: "German household",
  accept: [
    { audio: { any_of: ["deu"] } },
    {
      audio: { any_of: [ORIGINAL] },
      subtitles: { any_of: ["deu"], source: "any", forced: "exclude", sdh: "include" },
    },
  ],
  quality: { use_arr_cutoff: true, min_resolution: null },
  undetermined_audio: "unknown",
};

function ruleFrom(r: { any_of?: string[] | null; all_of?: string[] | null } | null | undefined) {
  if (!r) return { enabled: false, mode: "any_of" as Mode, langs: [] };
  if (r.all_of) return { enabled: true, mode: "all_of" as Mode, langs: [...r.all_of] };
  return { enabled: true, mode: "any_of" as Mode, langs: [...(r.any_of ?? [])] };
}

export function fromDef(def: TargetDef): TargetModel {
  return {
    name: def.name,
    alternatives: def.accept.map((a) => {
      const alt = emptyAlt();
      alt.audio = ruleFrom(a.audio);
      alt.subtitles = {
        ...ruleFrom(a.subtitles),
        source: a.subtitles?.source ?? "any",
        forced: a.subtitles?.forced ?? "exclude",
        sdh: a.subtitles?.sdh ?? "include",
      };
      return alt;
    }),
    useArrCutoff: def.quality?.use_arr_cutoff ?? true,
    minResolution: def.quality?.min_resolution ?? null,
    undeterminedAudio: def.undetermined_audio ?? "unknown",
    upgradeUntil: def.upgrade_until ?? null,
  };
}

/** `upgradeUntil` if it still leaves a later alternative to fall back on, else `null`. */
export function effectiveUpgradeUntil(m: TargetModel): number | null {
  const n = m.upgradeUntil;
  return n !== null && n >= 1 && n < m.alternatives.length ? n : null;
}

export function toDef(m: TargetModel): TargetDef {
  const upgradeUntil = effectiveUpgradeUntil(m);
  return {
    name: m.name.trim(),
    accept: m.alternatives.map((a) => {
      const alt: TargetDef["accept"][number] = {};
      if (a.audio.enabled) alt.audio = { [a.audio.mode]: [...a.audio.langs] };
      if (a.subtitles.enabled) {
        alt.subtitles = {
          [a.subtitles.mode]: [...a.subtitles.langs],
          source: a.subtitles.source,
          forced: a.subtitles.forced,
          sdh: a.subtitles.sdh,
        };
      }
      return alt;
    }),
    quality: { use_arr_cutoff: m.useArrCutoff, min_resolution: m.minResolution },
    undetermined_audio: m.undeterminedAudio,
    ...(upgradeUntil !== null && { upgrade_until: upgradeUntil }),
  };
}

export interface Problems {
  name?: string;
  form?: string;
  /** Per alternative index. */
  alts: (string | undefined)[];
}

/** The server's validation rules, checked before preview/save to avoid needless 400s. */
export function validate(m: TargetModel): Problems {
  const p: Problems = { alts: [] };
  const name = m.name.trim();
  if (!name) p.name = "Enter a name.";
  else if (name.length > NAME_MAX) p.name = `At most ${NAME_MAX} characters.`;
  if (m.alternatives.length < 1 || m.alternatives.length > MAX_ALTERNATIVES) {
    p.form = `A target needs 1–${MAX_ALTERNATIVES} alternatives.`;
  }
  p.alts = m.alternatives.map((a) => {
    if (!a.audio.enabled && !a.subtitles.enabled)
      return "Require audio, subtitles, or both in this alternative.";
    for (const [what, r] of [
      ["audio", a.audio],
      ["subtitles", a.subtitles],
    ] as const) {
      if (r.enabled && r.langs.length === 0) return `Pick at least one ${what} language.`;
      if (r.enabled && r.langs.length > MAX_LANGS) return `At most ${MAX_LANGS} ${what} languages.`;
    }
    return undefined;
  });
  return p;
}

export const hasProblems = (p: Problems) => !!(p.name || p.form || p.alts.some(Boolean));

/** One-line summary: "deu audio · or original audio + deu subs". */
export function summarize(def: TargetDef): string {
  const langs = (r: { any_of?: string[] | null; all_of?: string[] | null }) => {
    const list = (r.all_of ?? r.any_of ?? []).map((c) => (c === ORIGINAL ? "original" : c));
    return list.join(r.all_of ? " + " : " / ");
  };
  return def.accept
    .map((a) =>
      [a.audio && `${langs(a.audio)} audio`, a.subtitles && `${langs(a.subtitles)} subs`]
        .filter(Boolean)
        .join(" with "),
    )
    .join(" · or ");
}
