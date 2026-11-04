/**
 * The viewer's language wishes, kept in the browser (docs/specs/streaming.md §31): which audio
 * language to start with, which subtitles, and the subtitle choice last made with each audio
 * language. Nothing about a release is stored, only language codes.
 */
import type { Audio } from "./codec";
import type { Schemas } from "../../api/client";

type Subtitle = Schemas["StreamSubtitle"];

export type LangPrefs = {
  /** Preferred audio language (2 letters), "" = the file's default. */
  audio: string;
  /** "" = what the file says (and forced subtitles when the sound is not in `audio`), "off", or a language. */
  subs: string;
  /** The subtitle choice last made while a sound language played: a language, or "off". */
  byAudio: Record<string, string>;
};

const KEY = "predatarr.watch.lang.v1";
const MAX_LANGS = 40;

/** ISO 639-2 (both forms) and 639-1 to the two letters players use; unknown codes stay as they are. */
const TWO: Record<string, string> = {
  eng: "en",
  ger: "de",
  deu: "de",
  fre: "fr",
  fra: "fr",
  spa: "es",
  ita: "it",
  jpn: "ja",
  kor: "ko",
  chi: "zh",
  zho: "zh",
  rus: "ru",
  por: "pt",
  dut: "nl",
  nld: "nl",
  pol: "pl",
  swe: "sv",
  nor: "no",
  nob: "no",
  dan: "da",
  fin: "fi",
  tur: "tr",
  ara: "ar",
  hin: "hi",
  cze: "cs",
  ces: "cs",
  hun: "hu",
  gre: "el",
  ell: "el",
  heb: "he",
  ukr: "uk",
  rum: "ro",
  ron: "ro",
  tha: "th",
  vie: "vi",
  ind: "id",
  cat: "ca",
  bul: "bg",
  hrv: "hr",
  srp: "sr",
};

export const NAMES: Record<string, string> = {
  en: "English",
  de: "German",
  fr: "French",
  es: "Spanish",
  it: "Italian",
  ja: "Japanese",
  ko: "Korean",
  zh: "Chinese",
  ru: "Russian",
  pt: "Portuguese",
  nl: "Dutch",
  pl: "Polish",
  sv: "Swedish",
  no: "Norwegian",
  da: "Danish",
  fi: "Finnish",
  tr: "Turkish",
  ar: "Arabic",
  hi: "Hindi",
  cs: "Czech",
  hu: "Hungarian",
  el: "Greek",
  he: "Hebrew",
  uk: "Ukrainian",
  ro: "Romanian",
  th: "Thai",
  vi: "Vietnamese",
  id: "Indonesian",
  ca: "Catalan",
  bg: "Bulgarian",
  hr: "Croatian",
  sr: "Serbian",
};

/** `eng`, `en-US`, `EN` all come out as `en`; no language ("und", "") as "". */
export function lang2(code: string | null | undefined): string {
  const c = (code ?? "").trim().toLowerCase().split(/[-_]/)[0] ?? "";
  if (c === "" || c === "und" || c === "mul" || c === "zxx") return "";
  return TWO[c] ?? c;
}

const EMPTY: LangPrefs = { audio: "", subs: "", byAudio: {} };

const code = (v: unknown) => (typeof v === "string" && /^[a-z]{2,3}$/.test(v) ? v : "");

export function loadPrefs(): LangPrefs {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(KEY) ?? "null");
    if (typeof v !== "object" || v === null) return EMPTY;
    const o = v as Partial<Record<keyof LangPrefs, unknown>>;
    const subs = o.subs === "off" ? "off" : code(o.subs);
    const by: Record<string, string> = {};
    if (typeof o.byAudio === "object" && o.byAudio !== null) {
      for (const [k, val] of Object.entries(o.byAudio).slice(0, MAX_LANGS)) {
        const pick = val === "off" ? "off" : code(val);
        if (code(k) && pick) by[k] = pick;
      }
    }
    return { audio: code(o.audio), subs, byAudio: by };
  } catch {
    return EMPTY;
  }
}

export function savePrefs(p: LangPrefs) {
  try {
    localStorage.setItem(KEY, JSON.stringify(p));
  } catch {
    // Storage full or blocked: the wish lasts until the page closes.
  }
}

/** Remembers the subtitle choice made while `audioLang` played. */
export function rememberSubtitle(p: LangPrefs, audioLang: string, pick: string): LangPrefs {
  if (!audioLang) return p;
  const by = Object.fromEntries(
    Object.entries({ ...p.byAudio, [audioLang]: pick }).slice(-MAX_LANGS),
  );
  return { ...p, byAudio: by };
}

/** The track to start with among those that play: the first in the preferred language, else null. */
export function preferredAudio(
  tracks: readonly Audio[],
  playable: (a: Audio) => boolean,
  p: LangPrefs,
) {
  if (!p.audio) return null;
  return tracks.find((a) => playable(a) && lang2(a.language) === p.audio) ?? null;
}

/** What to show at the start: a subtitle track (index), none (`null`), or leave it to the file (`undefined`). */
export function chooseSubtitle(
  subs: readonly Subtitle[],
  audioLang: string,
  p: LangPrefs,
): number | null | undefined {
  const wish = (audioLang && p.byAudio[audioLang]) || p.subs;
  if (wish === "off") return null;
  // A subtitle file from the release only when the video has no track of its own in that language.
  const mine = subs
    .filter((s) => lang2(s.language) === wish)
    .sort((a, b) => Number(a.external) - Number(b.external));
  if (wish) {
    const full = mine.find((s) => !s.forced) ?? mine[0];
    if (full) return full.index;
    return undefined;
  }
  // Nothing wished: the sound is not in the language asked for, so a forced track (foreign
  // dialogue and signs) in that language, or any forced track, is the help the film itself marks.
  if (p.audio && audioLang !== p.audio) {
    const forced = subs.filter((s) => s.forced);
    return (forced.find((s) => lang2(s.language) === p.audio) ?? forced[0])?.index;
  }
  return undefined;
}
