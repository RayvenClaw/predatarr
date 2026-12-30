import { describe, expect, it } from "vitest";
import { APP_KINDS, appOf, hasSeasons, isMain, isMovies, isWorks, wordsOf } from "./apps";
import { itemTitle, seasonTitle } from "./format";

describe("the apps", () => {
  it("names each word once, in the order of the apps", () => {
    expect(wordsOf(["chaptarr", "sonarr", "readarr", "lidarr"], "titles")).toBe(
      "series, artists and authors",
    );
    expect(wordsOf(["radarr", "whisparr_v3"], "items")).toBe("movies");
    expect(wordsOf([], "items")).toBe("");
  });

  it("puts every kind into one shape", () => {
    for (const kind of APP_KINDS)
      expect([isMovies(kind), isWorks(kind), hasSeasons(kind)].filter(Boolean)).toHaveLength(1);
    expect(APP_KINDS.filter(isMain)).toEqual(["radarr", "sonarr"]);
    expect(appOf("something new").title).toBe("series");
  });

  it("names what has no number by its own title", () => {
    const base = { media: "episode" as const, season: null, episode: null };
    expect(itemTitle({ ...base, title: "Artist", episode_title: "Album" })).toBe("Artist · Album");
    expect(itemTitle({ ...base, title: "Site", season: 2021, episode_title: "Scene" })).toBe(
      "Site 2021 · Scene",
    );
    expect(seasonTitle(2021)).toBe("2021");
    expect(seasonTitle(0)).toBe("Specials");
  });
});
