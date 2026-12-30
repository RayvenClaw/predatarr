/** The editable form of a target (SPEC §4.1) and its conversion to/from the API definition. */
import type { Schemas } from "../../api/client";

export type TargetDef = Schemas["TargetDef"];
export type Mode = "any_of" | "all_of";
export type SubSource = Schemas["SubSource"];
export type Forced = Schemas["Forced"];
export type Sdh = Schemas["Sdh"];
export type UndeterminedAudio = Schemas["UndeterminedAudio"];
export type UndeterminedSubtitles = Schemas["UndeterminedSubtitles"];
export type SubtitleFix = Schemas["SubtitleFix"];

/** One hunt toggle of a target: `""` uses the instance's value. */
export type Tri = "" | "on" | "off";

export const ORIGINAL = "$original";
export const MAX_ALTERNATIVES = 8;
export const MAX_LANGS = 16;
export const NAME_MAX = 64;
export const RESOLUTIONS = [480, 576, 720, 1080, 2160] as const;
export const MAX_CF_SCORE = 1_000_000;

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
  /** Custom-format score floor as typed; empty means none. */
  minCfScore: string;
  meetsCutoffScore: boolean;
  rejectLowSources: boolean;
  /** Hunt policy over the instance's settings (SPEC §5.7). */
  huntMissing: Tri;
  huntQuality: Tri;
  huntAudio: Tri;
  /** `""` uses the instance's value. */
  subtitleFix: SubtitleFix | "";
  undeterminedAudio: UndeterminedAudio;
  /** Unclear subtitle data (an untagged track, external files not read yet). */
  undeterminedSubtitles: UndeterminedSubtitles;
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

/** The starting point for a new target. */
export const ENGLISH_HOUSEHOLD: TargetDef = {
  name: "English household",
  accept: [{ audio: { any_of: ["eng"] } }],
  quality: { use_arr_cutoff: true, min_resolution: null, reject_low_sources: true },
  undetermined_audio: "unknown",
  undetermined_subtitles: "fail",
};

const triOf = (v: boolean | null | undefined): Tri => (v == null ? "" : v ? "on" : "off");
const boolOf = (t: Tri) => t === "on";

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
    minCfScore: def.quality?.min_cf_score == null ? "" : String(def.quality.min_cf_score),
    meetsCutoffScore: def.quality?.meets_cutoff_score ?? false,
    // Absent on targets saved before the setting existed: those keep accepting every source.
    rejectLowSources: def.quality?.reject_low_sources ?? false,
    huntMissing: triOf(def.hunt?.hunt_missing),
    huntQuality: triOf(def.hunt?.hunt_quality),
    huntAudio: triOf(def.hunt?.hunt_audio),
    subtitleFix: def.hunt?.subtitle_fix ?? "",
    undeterminedAudio: def.undetermined_audio ?? "unknown",
    // Absent on targets saved before the setting existed: those keep "unknown".
    undeterminedSubtitles: def.undetermined_subtitles ?? "unknown",
    upgradeUntil: def.upgrade_until ?? null,
  };
}

/** The typed score floor as a whole number in range, else `null`. */
export function cfScore(raw: string): number | null {
  const t = raw.trim();
  if (!/^-?\d{1,7}$/.test(t)) return null;
  const n = Number(t);
  return Math.abs(n) <= MAX_CF_SCORE ? n : null;
}

/** `upgradeUntil` if it still leaves a later alternative to fall back on, else `null`. */
export function effectiveUpgradeUntil(m: TargetModel): number | null {
  const n = m.upgradeUntil;
  return n !== null && n >= 1 && n < m.alternatives.length ? n : null;
}

export function toDef(m: TargetModel): TargetDef {
  const upgradeUntil = effectiveUpgradeUntil(m);
  const hunt: NonNullable<TargetDef["hunt"]> = {
    ...(m.huntMissing && { hunt_missing: boolOf(m.huntMissing) }),
    ...(m.huntQuality && { hunt_quality: boolOf(m.huntQuality) }),
    ...(m.huntAudio && { hunt_audio: boolOf(m.huntAudio) }),
    ...(m.subtitleFix && { subtitle_fix: m.subtitleFix }),
  };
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
    quality: {
      use_arr_cutoff: m.useArrCutoff,
      min_resolution: m.minResolution,
      ...(cfScore(m.minCfScore) !== null && { min_cf_score: cfScore(m.minCfScore) }),
      ...(m.meetsCutoffScore && { meets_cutoff_score: true }),
      reject_low_sources: m.rejectLowSources,
    },
    undetermined_audio: m.undeterminedAudio,
    undetermined_subtitles: m.undeterminedSubtitles,
    ...(upgradeUntil !== null && { upgrade_until: upgradeUntil }),
    ...(Object.keys(hunt).length > 0 && { hunt }),
  };
}

/**
 * An alternative's problem, and which of its rules it is about ("both": both rules' languages, or
 * the whole alternative).
 */
export interface AltProblem {
  text: string;
  side: "audio" | "subtitles" | "both";
}

export interface Problems {
  name?: string;
  form?: string;
  cfScore?: string;
  /** Per alternative index. */
  alts: (AltProblem | undefined)[];
}

/** A rule whose languages the server refuses: none picked (`few`), or more than it takes. */
interface RuleProblem {
  side: "audio" | "subtitles";
  few: boolean;
}

const ruleProblemText = ({ side, few }: RuleProblem) =>
  few ? `Pick at least one ${side} language.` : `At most ${MAX_LANGS} ${side} languages.`;

/** The server's validation rules, checked before preview/save to avoid needless 400s. */
export function validate(m: TargetModel): Problems {
  const p: Problems = { alts: [] };
  const name = m.name.trim();
  if (!name) p.name = "Enter a name.";
  // Characters, as the server counts them: `length` counts an emoji twice.
  else if ([...name].length > NAME_MAX) p.name = `At most ${NAME_MAX} characters.`;
  else if (/\p{Cc}/u.test(name)) p.name = "Use no tabs or line breaks.";
  if (m.minCfScore.trim() && cfScore(m.minCfScore) === null)
    p.cfScore = `A whole number from -${MAX_CF_SCORE} to ${MAX_CF_SCORE}.`;
  // None at all: every language passes.
  if (m.alternatives.length > MAX_ALTERNATIVES) {
    p.form = `A target takes at most ${MAX_ALTERNATIVES} alternatives.`;
  }
  p.alts = m.alternatives.map((a): AltProblem | undefined => {
    if (!a.audio.enabled && !a.subtitles.enabled)
      return { text: "Require audio, subtitles, or both in this alternative.", side: "both" };
    const wrong = (["audio", "subtitles"] as const).flatMap((side): RuleProblem[] => {
      const n = a[side].langs.length;
      if (!a[side].enabled || (n > 0 && n <= MAX_LANGS)) return [];
      return [{ side, few: n === 0 }];
    });
    const [first, second] = wrong;
    if (!first) return undefined;
    if (!second) return { text: ruleProblemText(first), side: first.side };
    // Both rules: one problem that names both, so each rule's controls are described by it.
    let text = `${ruleProblemText(first)} ${ruleProblemText(second)}`;
    if (first.few && second.few) text = "Pick at least one audio and one subtitles language.";
    else if (!first.few && !second.few)
      text = `At most ${MAX_LANGS} audio and ${MAX_LANGS} subtitles languages.`;
    return { text, side: "both" };
  });
  return p;
}

export const hasProblems = (p: Problems) =>
  !!(p.name || p.form || p.cfScore || p.alts.some(Boolean));
