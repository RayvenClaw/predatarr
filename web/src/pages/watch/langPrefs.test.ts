import { beforeEach, describe, expect, it } from "vitest";
import type { Audio } from "./codec";
import {
  chooseSubtitle,
  lang2,
  loadPrefs,
  preferredAudio,
  rememberSubtitle,
  savePrefs,
} from "./langPrefs";

const audio = (index: number, language: string): Audio => ({
  index,
  language,
  name: "",
  codec: "mp4a.40.2",
  channels: 2,
  sample_rate: 48000,
  default: index === 0,
});
const sub = (index: number, language: string, forced = false, external = false) => ({
  external,
  index,
  language,
  name: "",
  default: false,
  forced,
});

describe("language codes", () => {
  it("makes the three-letter and regional forms two letters", () => {
    expect(lang2("eng")).toBe("en");
    expect(lang2("ger")).toBe("de");
    expect(lang2("de-AT")).toBe("de");
    expect(lang2("und")).toBe("");
    expect(lang2(null)).toBe("");
    expect(lang2("xyz")).toBe("xyz");
  });
});

describe("the stored wishes", () => {
  beforeEach(() => localStorage.clear());
  it("round trips and drops anything that is not a language code", () => {
    savePrefs({ audio: "de", subs: "off", byAudio: { en: "de", fr: "off" } });
    expect(loadPrefs()).toEqual({ audio: "de", subs: "off", byAudio: { en: "de", fr: "off" } });
    localStorage.setItem(
      "predatarr.watch.lang.v1",
      JSON.stringify({ audio: "<x>", subs: 5, byAudio: { en: "<script>", "!!": "de", de: "en" } }),
    );
    expect(loadPrefs()).toEqual({ audio: "", subs: "", byAudio: { de: "en" } });
    localStorage.setItem("predatarr.watch.lang.v1", "not json");
    expect(loadPrefs().audio).toBe("");
  });

  it("remembers the last subtitle choice per sound language", () => {
    let p = loadPrefs();
    p = rememberSubtitle(p, "ja", "en");
    p = rememberSubtitle(p, "en", "off");
    p = rememberSubtitle(p, "", "de");
    expect(p.byAudio).toEqual({ ja: "en", en: "off" });
  });
});

describe("what plays at the start", () => {
  const tracks = [audio(0, "eng"), audio(1, "ger")];
  it("takes the first playable track in the preferred language", () => {
    const p = { audio: "de", subs: "", byAudio: {} };
    expect(preferredAudio(tracks, () => true, p)?.index).toBe(1);
    expect(preferredAudio(tracks, (a) => a.index === 0, p)).toBeNull();
    expect(preferredAudio(tracks, () => true, { ...p, audio: "" })).toBeNull();
    expect(preferredAudio(tracks, () => true, { ...p, audio: "fr" })).toBeNull();
  });

  const subs = [sub(0, "eng"), sub(1, "ger", true), sub(2, "ger")];
  it("shows the subtitle language wished, a full track before a forced one", () => {
    expect(chooseSubtitle(subs, "en", { audio: "", subs: "de", byAudio: {} })).toBe(2);
    expect(
      chooseSubtitle([sub(1, "ger", true)], "en", { audio: "", subs: "de", byAudio: {} }),
    ).toBe(1);
    expect(chooseSubtitle(subs, "en", { audio: "", subs: "off", byAudio: {} })).toBeNull();
    expect(chooseSubtitle(subs, "en", { audio: "", subs: "fr", byAudio: {} })).toBeUndefined();
  });

  it("takes a subtitle file of the release only when the video has none in that language", () => {
    const list = [sub(0, "ger", false, true), sub(1, "ger"), sub(2, "eng", false, true)];
    expect(chooseSubtitle(list, "en", { audio: "", subs: "de", byAudio: {} })).toBe(1);
    expect(chooseSubtitle(list, "en", { audio: "", subs: "en", byAudio: {} })).toBe(2);
  });

  it("lets the choice made with that sound language win", () => {
    const p = { audio: "", subs: "de", byAudio: { ja: "en", en: "off" } };
    expect(chooseSubtitle(subs, "ja", p)).toBe(0);
    expect(chooseSubtitle(subs, "en", p)).toBeNull();
    expect(chooseSubtitle(subs, "fr", p)).toBe(2);
  });

  it("shows forced subtitles when the sound is not the preferred language, and only then", () => {
    const p = { audio: "de", subs: "", byAudio: {} };
    expect(chooseSubtitle(subs, "en", p)).toBe(1);
    expect(chooseSubtitle(subs, "de", p)).toBeUndefined();
    expect(chooseSubtitle(subs, "en", { ...p, audio: "" })).toBeUndefined();
    expect(chooseSubtitle([sub(0, "eng", true)], "ja", p)).toBe(0);
  });
});
