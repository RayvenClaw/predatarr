import { describe, expect, it } from "vitest";
import { EMPTY_FILTERS, parseFilters, toQuery, writeFilters, type Filters } from "./filters";

const FULL: Filters = {
  status: ["violation", "missing"],
  kind: ["audio", "subtitle"],
  hunt_state: ["cooldown", "exhausted"],
  instance: 3,
  series: 12,
  target: 4,
  quality: "WEBDL-1080p",
  blocked: null,
  blocked_reason: "no_dub",
  media: "episode",
  audio_has: "eng",
  audio_lacks: "deu",
  sub_has: "jpn",
  sub_lacks: "fra",
  q: "star trek",
  sort: "last_searched",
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

  it("takes one known blocked reason, which stands instead of the plain blocked filter", () => {
    const f = parseFilters(new URLSearchParams("blocked=false&blocked_reason=dub_refused_quality"));
    expect(f).toEqual({ ...EMPTY_FILTERS, blocked_reason: "dub_refused_quality" });
    expect(toQuery(f)).toEqual({ blocked_reason: "dub_refused_quality" });
    expect(parseFilters(new URLSearchParams("blocked=true&blocked_reason=nope"))).toEqual({
      ...EMPTY_FILTERS,
      blocked: true,
    });
  });

  it("keeps a series only with its instance, as the server needs both", () => {
    const f = parseFilters(new URLSearchParams("series=12&target=0"));
    expect(f).toEqual(EMPTY_FILTERS);
    expect(toQuery({ ...EMPTY_FILTERS, series: 12 })).toEqual({});
    expect(writeFilters({ ...EMPTY_FILTERS, series: 12 }).toString()).toBe("");
  });

  it("keeps a quality name only as the server takes it", () => {
    const q = (raw: string) => parseFilters(new URLSearchParams({ quality: raw })).quality;
    expect(q(" Bluray-2160p ")).toBe("Bluray-2160p");
    expect(q("")).toBeNull();
    expect(q("a\tb")).toBeNull();
    expect(q("é".repeat(32))).toBe("é".repeat(32));
    expect(q("é".repeat(33))).toBeNull(); // 66 bytes: over the server's 64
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
      series: 12,
      target: 4,
      quality: "WEBDL-1080p",
      blocked_reason: "no_dub",
      media: "episode",
      audio_has: "eng",
      audio_lacks: "deu",
      sub_has: "jpn",
      sub_lacks: "fra",
      q: "star trek",
      sort: "last_searched",
      subs_unclear: true,
    });
    expect(toQuery(EMPTY_FILTERS)).toEqual({});
  });
});
