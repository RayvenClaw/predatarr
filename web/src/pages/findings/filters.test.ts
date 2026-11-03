import { describe, expect, it } from "vitest";
import { EMPTY_FILTERS, parseFilters, toQuery, writeFilters, type Filters } from "./filters";

const FULL: Filters = {
  status: ["violation", "missing"],
  kind: ["audio", "subtitle"],
  hunt_state: ["cooldown", "exhausted"],
  instance: 3,
  blocked: true,
  media: "episode",
  audio_has: "eng",
  audio_lacks: "deu",
  sub_has: "jpn",
  sub_lacks: "fra",
  q: "star trek",
  sort: "-added",
  group: true,
  subs_unclear: true,
};

describe("findings URL filter state", () => {
  it("round-trips every filter through the search params", () => {
    const sp = writeFilters(FULL);
    expect(parseFilters(new URLSearchParams(sp.toString()))).toEqual(FULL);
  });

  it("writes nothing for the defaults", () => {
    expect(writeFilters(EMPTY_FILTERS).toString()).toBe("");
    expect(parseFilters(new URLSearchParams())).toEqual(EMPTY_FILTERS);
  });

  it("keeps unrelated params such as the open item", () => {
    const sp = writeFilters({ ...EMPTY_FILTERS, kind: ["quality"] }, new URLSearchParams("item=9"));
    expect(sp.get("item")).toBe("9");
    expect(sp.get("kind")).toBe("quality");
  });

  it("drops invalid values instead of passing them to the server", () => {
    const f = parseFilters(
      new URLSearchParams(
        "status=violation,bogus,ok&kind=nope&hunt_state=burnt&instance=-1&blocked=maybe&media=book&audio_has=%3Cx%3E&sort=evil&group=yes",
      ),
    );
    expect(f).toEqual({ ...EMPTY_FILTERS, status: ["violation", "ok"] });
  });

  it("normalizes list order so equal filters share one URL", () => {
    const a = parseFilters(new URLSearchParams("status=ok,violation"));
    expect(writeFilters(a).toString()).toBe("status=violation%2Cok");
  });

  it("builds the API query", () => {
    expect(toQuery(FULL)).toEqual({
      status: "violation,missing",
      kind: "audio,subtitle",
      hunt_state: "cooldown,exhausted",
      instance: 3,
      blocked: true,
      media: "episode",
      audio_has: "eng",
      audio_lacks: "deu",
      sub_has: "jpn",
      sub_lacks: "fra",
      q: "star trek",
      sort: "-added",
      subs_unclear: true,
    });
    expect(toQuery(EMPTY_FILTERS)).toEqual({});
  });
});
