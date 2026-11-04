/** The viewer's language wishes for sound and subtitles (spec streaming.md §31), kept in the browser. */
import { useState } from "react";
import { Field, Select } from "../../components/ui";
import type { Ready } from "./codec";
import { lang2, loadPrefs, NAMES, savePrefs, type LangPrefs } from "./langPrefs";
import s from "./Watch.module.css";

const COMMON = ["en", "de", "fr", "es", "it", "ja", "ko", "zh", "ru", "pt", "nl", "pl"];

const nameOf = (code: string) => NAMES[code] ?? code.toUpperCase();

export function LangSettings({ ready }: { ready: Ready }) {
  const [prefs, setPrefs] = useState<LangPrefs>(loadPrefs);
  const change = (next: LangPrefs) => {
    setPrefs(next);
    savePrefs(next);
  };
  // The languages of this film first, then the usual ones.
  const inFilm = [...ready.audio, ...ready.subtitles].map((t) => lang2(t.language)).filter(Boolean);
  const codes = [...new Set([...inFilm, prefs.audio, ...COMMON].filter(Boolean))];
  return (
    <details className={s.panel}>
      <summary>Language and subtitles</summary>
      <div className={s.langs}>
        <Field label="Sound language" hint="Starts with this sound when the film has it.">
          {(p) => (
            <Select
              {...p}
              value={prefs.audio}
              onChange={(e) => change({ ...prefs, audio: e.target.value })}
            >
              <option value="">The file's own choice</option>
              {codes.map((c) => (
                <option key={c} value={c}>
                  {nameOf(c)}
                </option>
              ))}
            </Select>
          )}
        </Field>
        <Field
          label="Subtitles"
          hint="Without a choice, forced subtitles show when the sound is not in your language. What you pick in the player is remembered for each sound language."
        >
          {(p) => (
            <Select
              {...p}
              value={prefs.subs}
              onChange={(e) => change({ ...prefs, subs: e.target.value })}
            >
              <option value="">The file's own choice</option>
              <option value="off">Off</option>
              {codes.map((c) => (
                <option key={c} value={c}>
                  {nameOf(c)}
                </option>
              ))}
            </Select>
          )}
        </Field>
        <p className={s.meta}>Applies the next time a film starts.</p>
      </div>
    </details>
  );
}
