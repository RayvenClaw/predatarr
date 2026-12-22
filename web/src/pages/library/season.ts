/** Season comparison: which files stand apart from the rest of their season (spec §3a). */
import type { LibraryEpisode, LibraryFile } from "./model";

export interface Difference {
  what: "quality" | "release group" | "audio";
  /** What this file has, and what the rest of its season has. */
  own: string;
  usual: string;
}

/** Fewer files than this say nothing about what is usual. */
const MIN_FILES = 4;
/** The share of the files that must agree; below it the season is mixed and nothing stands out. */
const USUAL_SHARE = 0.75;

/** ISO 639-2 has two codes for these languages (MKV files tend to one, MP4 files to the other). */
const SAME_CODE = new Map<string, string>(
  "alb sqi arm hye baq eus bur mya chi zho cze ces dut nld fre fra geo kat ger deu gre ell ice isl mac mkd mao mri may msa per fas rum ron slo slk tib bod wel cym"
    .split(" ")
    .flatMap((code, i, all) => (i % 2 ? [] : [[code, all[i + 1] ?? code]])),
);

/** The languages as a set: neither order, repeats nor the spelling of a code is a difference. */
function audioKey(text: string | null | undefined) {
  const codes = (text ?? "")
    .toLowerCase()
    .split("/")
    .map((c) => c.trim())
    .filter(Boolean)
    .map((c) => SAME_CODE.get(c) ?? c);
  // An untagged track may be any language, so the file cannot be compared.
  if (codes.some((c) => c === "und" || c === "unknown")) return "";
  return [...new Set(codes)].sort().join("/");
}

const plain = (text: string | null | undefined) => (text ?? "").trim().toLowerCase();

/** What is compared: how it is shown, and the key two files share when they agree ("" = unknown). */
const FIELDS: [Difference["what"], (f: LibraryFile) => string, (f: LibraryFile) => string][] = [
  ["quality", (f) => f.quality, (f) => (plain(f.quality) === "unknown" ? "" : plain(f.quality))],
  ["release group", (f) => f.release_group ?? "", (f) => plain(f.release_group)],
  ["audio", (f) => f.audio_languages ?? "", (f) => audioKey(f.audio_languages)],
];

/**
 * The files of one season that differ from what at least three quarters of it share, by file id.
 * A file counts once however many episodes it holds, and a value the *arr does not know is neither
 * a difference nor a vote.
 */
export function seasonDifferences(
  episodes: LibraryEpisode[],
  files: ReadonlyMap<number, LibraryFile>,
): Map<number, Difference[]> {
  const out = new Map<number, Difference[]>();
  const ids = new Set(episodes.flatMap((e) => e.file_id ?? []));
  const own = [...ids].flatMap((id) => files.get(id) ?? []);
  for (const [what, show, key] of FIELDS) {
    const byKey = new Map<string, LibraryFile[]>();
    let known = 0;
    for (const f of own) {
      const k = key(f);
      if (!k) continue;
      known += 1;
      const same = byKey.get(k);
      if (same) same.push(f);
      else byKey.set(k, [f]);
    }
    if (known < MIN_FILES) continue;
    const usual = [...byKey.values()].find((same) => same.length >= known * USUAL_SHARE);
    const example = usual?.[0];
    if (!example) continue;
    for (const same of byKey.values()) {
      if (same === usual) continue;
      for (const f of same) {
        const list = out.get(f.id) ?? [];
        list.push({ what, own: show(f), usual: show(example) });
        out.set(f.id, list);
      }
    }
  }
  return out;
}

/** "quality HDTV-720p instead of WEBDL-1080p, release group X instead of NTb" */
export const differenceText = (list: Difference[]) =>
  list.map((d) => `${d.what} ${d.own} instead of ${d.usual}`).join(", ");
