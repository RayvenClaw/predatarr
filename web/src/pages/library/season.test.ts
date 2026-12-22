import { describe, expect, it } from "vitest";
import type { LibraryEpisode, LibraryFile } from "./model";
import { differenceText, seasonDifferences } from "./season";

const file = (id: number, over: Partial<LibraryFile> = {}): LibraryFile => ({
  id,
  languages: [],
  quality: "WEBDL-1080p",
  relative_path: `${id}.mkv`,
  size: 1,
  release_group: "NTb",
  audio_languages: "ger/eng",
  ...over,
});

const episode = (n: number, file_id: number | null): LibraryEpisode => ({
  item_id: n,
  arr_id: n,
  season: 1,
  episode: n,
  monitored: true,
  file_id,
});

/** One episode per file; the result as text by file id. */
function compare(files: LibraryFile[], episodes = files.map((f, i) => episode(i + 1, f.id))) {
  const found = seasonDifferences(episodes, new Map(files.map((f) => [f.id, f])));
  return Object.fromEntries([...found].map(([id, list]) => [id, differenceText(list)]));
}

describe("season comparison", () => {
  it("finds nothing in a season that agrees", () => {
    expect(compare([1, 2, 3, 4].map((id) => file(id)))).toEqual({});
  });

  it("names every way a file differs, beside what the season has", () => {
    const odd = file(4, {
      quality: "HDTV-720p",
      release_group: "LOL",
      audio_languages: "eng",
    });
    expect(compare([file(1), file(2), file(3), odd])).toEqual({
      4: "quality HDTV-720p instead of WEBDL-1080p, release group LOL instead of NTb, audio eng instead of ger/eng",
    });
  });

  it("needs four files and three quarters of them to agree", () => {
    const odd = (id: number) => file(id, { quality: "HDTV-720p" });
    expect(compare([file(1), file(2), odd(3)])).toEqual({});
    expect(compare([file(1), file(2), file(3), odd(4), odd(5)])).toEqual({});
    expect(
      Object.keys(compare([1, 2, 3, 4, 5, 6].map((i) => file(i)).concat(odd(7), odd(8)))),
    ).toEqual(["7", "8"]);
  });

  it("judges each value on its own: mixed groups do not hide an odd quality", () => {
    const files = ["A", "B", "C", "D"].map((release_group, i) =>
      file(i + 1, { release_group, quality: i === 3 ? "SDTV" : "WEBDL-1080p" }),
    );
    expect(compare(files)).toEqual({ 4: "quality SDTV instead of WEBDL-1080p" });
  });

  it("does not take spelling, order or repeats for a difference", () => {
    const same = file(4, { release_group: "ntb", audio_languages: "eng / deu/deu" });
    expect(compare([file(1), file(2), file(3), same])).toEqual({});
  });

  it("neither reports nor counts what is not known", () => {
    const blank = { quality: "Unknown", release_group: null, audio_languages: null };
    expect(compare([file(1), file(2), file(3), file(4), file(5, blank)])).toEqual({});
    expect(
      compare([file(1), file(2), file(3), file(4), file(5, { audio_languages: "und/eng" })]),
    ).toEqual({});
    // Three known values are too few, whatever the fifth file adds.
    const files = [
      file(1),
      file(2),
      file(3, { release_group: "X" }),
      file(4, blank),
      file(5, blank),
    ];
    expect(compare(files)).toEqual({});
  });

  it("counts a file with several episodes once", () => {
    const files = [file(1), file(2, { quality: "SDTV" }), file(3, { quality: "SDTV" })];
    const episodes = [1, 1, 1, 1, 1, 1, 2, 3].map((id, i) => episode(i + 1, id));
    expect(compare(files, episodes)).toEqual({});
  });
});
