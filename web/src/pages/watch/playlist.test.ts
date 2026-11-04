import { beforeEach, describe, expect, it } from "vitest";
import type { Entry } from "./files";
import {
  compareNames,
  episodeOf,
  inFolder,
  labelOf,
  loadAutoplay,
  positionOf,
  saveAutoplay,
  videosInOrder,
} from "./playlist";

const video = (id: number, name: string): Entry => ({
  id,
  name,
  size: 1,
  size_exact: true,
  resume_key: "",
  watched: false,
  resume_seconds: 0,
  kind: "video",
  parts: 1,
  packing: "file",
  encrypted: false,
});

describe("episode names", () => {
  it("reads the usual forms", () => {
    expect(episodeOf("Show.S01E03.1080p.mkv")).toEqual({ season: 1, episode: 3 });
    expect(episodeOf("dir/show s2 e10.mkv")).toEqual({ season: 2, episode: 10 });
    expect(episodeOf("Show 3x07.avi")).toEqual({ season: 3, episode: 7 });
    expect(episodeOf("Show - Episode 12.mkv")).toEqual({ season: 0, episode: 12 });
    expect(episodeOf("Show.EP4.mkv")).toEqual({ season: 0, episode: 4 });
    expect(episodeOf("Film.2020.1080p.mkv")).toBeNull();
    expect(episodeOf("x264-1280x720.mkv")).toBeNull();
  });

  it("labels a video by its episode or its name", () => {
    expect(labelOf("Season 1/Show.S01E03.mkv")).toBe("S01E03");
    expect(labelOf("a/b/Film.mkv")).toBe("Film.mkv");
  });
});

describe("the order of a pack", () => {
  it("puts E2 before E10, whatever the order the release lists them in", () => {
    const list = [
      video(0, "Show.S01E10.mkv"),
      video(1, "Show.S01E02.mkv"),
      video(2, "Show.S02E01.mkv"),
      video(3, "Show.S01E01.mkv"),
    ];
    expect(videosInOrder(list).map((e) => e.id)).toEqual([3, 1, 0, 2]);
  });

  it("orders names without numbers naturally and leaves samples out", () => {
    const list = [
      video(0, "part10.mkv"),
      video(1, "part2.mkv"),
      video(2, "Sample/sample.mkv"),
      { ...video(3, "readme.txt"), kind: "other" },
    ];
    expect(videosInOrder(list).map((e) => e.id)).toEqual([1, 0]);
    expect(videosInOrder([video(5, "sample.mkv")]).map((e) => e.id)).toEqual([5]);
    expect(compareNames("Show.S01E01.mkv", "bonus.mkv")).toBeLessThan(0);
  });

  it("finds the video playing by its path, or by its name when that is unique", () => {
    const order = videosInOrder([video(0, "A/Show.S01E01.mkv"), video(1, "B/Show.S01E02.mkv")]);
    expect(positionOf(order, "A/Show.S01E01.mkv")).toBe(0);
    expect(positionOf(order, "Show.S01E02.mkv")).toBe(1);
    expect(positionOf(order, "other.mkv")).toBe(-1);
    expect(positionOf(order, null)).toBe(-1);
    const twins = [video(0, "A/x.mkv"), video(1, "B/x.mkv")];
    expect(positionOf(twins, "x.mkv")).toBe(-1);
  });

  it("orders a folder's entries the same way", () => {
    const entries = [
      { id: 1, name: "Show S01E10 1080p" },
      { id: 2, name: "Show S01E09 1080p" },
    ];
    expect(inFolder(entries).map((e) => e.id)).toEqual([2, 1]);
  });
});

describe("autoplay", () => {
  beforeEach(() => localStorage.clear());
  it("is on until the viewer turns it off, and stays off", () => {
    expect(loadAutoplay()).toBe(true);
    saveAutoplay(false);
    expect(loadAutoplay()).toBe(false);
    saveAutoplay(true);
    expect(loadAutoplay()).toBe(true);
  });
});
