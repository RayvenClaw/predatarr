import { afterEach, describe, expect, it, vi } from "vitest";
import {
  acceptHigh10,
  asHigh,
  audioLabel,
  audioName,
  checkPlayability,
  videoFamily,
  type Audio,
  type Ready,
  type Supported,
} from "./codec";

function ready(over: Partial<Ready> = {}): Ready {
  return {
    release_name: "Film.2020.1080p",
    resume_key: "opaque",
    copy_key: "opaque",
    duration_ms: 7_200_000,
    segments: 1500,
    video_codec: "avc1.640028",
    width: 1920,
    height: 1080,
    video_range: "SDR",
    video_converted: false,
    previews: false,
    audio: [
      {
        index: 0,
        codec: "ac-3",
        language: "eng",
        name: "",
        channels: 6,
        sample_rate: 48_000,
        default: true,
        converted_from: null,
      },
      {
        index: 1,
        codec: "mp4a.40.2",
        language: "deu",
        name: "",
        channels: 2,
        sample_rate: 48_000,
        default: false,
        converted_from: null,
      },
    ],
    subtitles: [],
    image_subtitles: [],
    chapters: [],
    health: { verdict: "ok", missing: 0, sampled: 20, mbps: 12, bitrate_mbps: 3, slow: false },
    missing_articles: 0,
    unavailable_articles: 0,
    gap_bytes: 0,
    silent_audio_frames: 0,
    ...over,
  };
}

const only =
  (...codecs: string[]): Supported =>
  async (type) =>
    codecs.some((c) => type.includes(c));

describe("videoFamily", () => {
  it("names the codec families and who plays them", () => {
    expect(videoFamily("avc1.640028").name).toBe("H.264");
    expect(videoFamily("hvc1.1.6.L120.90").name).toBe("HEVC (H.265)");
    expect(videoFamily("hev1.2.4.L153.B0").who).toContain("Safari");
    expect(videoFamily("av01.0.08M.10").name).toBe("AV1");
    expect(videoFamily("vp09.00.10.08").name).toBe("VP9");
    expect(videoFamily("vp09.00.10.08").who).toContain("Firefox");
    expect(videoFamily("dvh1.05.06").name).toBe("dvh1.05.06");
  });

  it("does not promise every browser for the rare H.264 profiles", () => {
    expect(videoFamily("avc1.6e0032").name).toBe("10-bit H.264 (High 10 profile)");
    expect(videoFamily("avc1.6E0032").who).toContain("Firefox refuses it");
    expect(videoFamily("avc1.7a0032").name).toContain("High 4:2:2");
    expect(videoFamily("avc1.f40032").name).toContain("High 4:4:4");
    expect(videoFamily("avc1.640032").who).toBe("every current browser");
  });

  it("names audio codecs", () => {
    expect(audioName("mp4a.40.2")).toBe("AAC");
    expect(audioName("ac-3")).toBe("Dolby Digital (AC-3)");
    expect(audioName("ec-3")).toBe("Dolby Digital Plus (E-AC-3)");
    expect(audioName("dtsc")).toBe("DTS");
    expect(audioName("dtsh")).toBe("DTS");
    expect(audioName("dtsl")).toBe("DTS-HD Master Audio");
    expect(audioName("opus")).toBe("Opus");
    expect(audioName("mp4a.6B")).toBe("MP3");
    expect(audioName("mp4a.69")).toBe("MP3");
    expect(audioName("weird")).toBe("weird");
  });
});

describe("checkPlayability", () => {
  it("plays the default audio when the browser decodes it", async () => {
    const p = await checkPlayability(ready(), async () => true);
    expect(p).toMatchObject({ kind: "ok", audio: 0, fellBackFrom: null, missing: [] });
  });

  it("explains an undecodable video and never looks at the audio", async () => {
    const asked: string[] = [];
    const p = await checkPlayability(ready({ video_codec: "hvc1.1.6.L120.90" }), async (t) => {
      asked.push(t);
      return false;
    });
    expect(p).toMatchObject({ kind: "video", family: { name: "HEVC (H.265)" } });
    expect(asked).toHaveLength(1);
  });

  it("offers a refused High 10 film under the name this browser accepts", async () => {
    const r = ready({ video_codec: "avc1.6e0032" });
    const p = await checkPlayability(r, only('avc1.640032"'));
    expect(p).toMatchObject({ kind: "video", tryAs: "avc1.640032" });
  });

  it("offers nothing when the browser refuses High as well, or the profile is another", async () => {
    const hi10 = await checkPlayability(ready({ video_codec: "avc1.6e0032" }), async () => false);
    expect(hi10).toMatchObject({ kind: "video", tryAs: null });
    const hi422 = await checkPlayability(ready({ video_codec: "avc1.7a0032" }), only("avc1.64"));
    expect(hi422).toMatchObject({ kind: "video", tryAs: null });
  });

  it("falls back to another audio track when the default cannot be decoded", async () => {
    const p = await checkPlayability(ready(), only("avc1.640028,mp4a", 'avc1.640028"'));
    expect(p).toMatchObject({
      kind: "ok",
      audio: 1,
      fellBackFrom: "Dolby Digital (AC-3)",
      missing: ["Dolby Digital (AC-3)"],
    });
  });

  it("tries the default track first whatever the file order", async () => {
    const r = ready({
      audio: [
        {
          index: 0,
          codec: "mp4a.40.2",
          language: "eng",
          name: "",
          channels: 2,
          sample_rate: 48_000,
          default: false,
          converted_from: null,
        },
        {
          index: 1,
          codec: "opus",
          language: "deu",
          name: "",
          channels: 2,
          sample_rate: 48_000,
          default: true,
          converted_from: null,
        },
      ],
    });
    const p = await checkPlayability(r, async () => true);
    expect(p).toMatchObject({ audio: 1, fellBackFrom: null });
  });

  it("plays without sound when no track can be decoded, naming them", async () => {
    const p = await checkPlayability(ready(), only('avc1.640028"'));
    expect(p).toMatchObject({
      kind: "ok",
      audio: null,
      fellBackFrom: null,
      missing: ["Dolby Digital (AC-3)", "AAC"],
    });
  });

  it("passes the picture size and bitrate with the video question", async () => {
    let seen: unknown;
    await checkPlayability(ready(), async (_t, v) => {
      seen ??= v;
      return true;
    });
    expect(seen).toEqual({ width: 1920, height: 1080, mbps: 24 });
  });

  it("copes with a film without audio", async () => {
    const p = await checkPlayability(ready({ audio: [] }), async () => true);
    expect(p).toMatchObject({ kind: "ok", audio: null, fellBackFrom: null, missing: [] });
  });
});

describe("acceptHigh10", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("names High only for High 10, in a mixed codecs list too", () => {
    expect(asHigh("avc1.6e0032")).toBe("avc1.640032");
    expect(asHigh('video/mp4; codecs="avc1.6E0032,mp4a.40.2"')).toBe(
      'video/mp4; codecs="avc1.640032,mp4a.40.2"',
    );
    expect(asHigh("avc1.640032")).toBeNull();
    expect(asHigh("hvc1.1.6.L120.90")).toBeNull();
  });

  it("changes the name for the browser until it is undone", () => {
    const seen: string[] = [];
    class FakeMediaSource {
      static isTypeSupported(t: string) {
        seen.push(t);
        return t.includes("avc1.64");
      }
      addSourceBuffer(t: string) {
        seen.push(t);
        return t;
      }
    }
    vi.stubGlobal("MediaSource", FakeMediaSource);
    const hi10 = 'video/mp4; codecs="avc1.6e0032"';
    const high = 'video/mp4; codecs="avc1.640032"';

    expect(MediaSource.isTypeSupported(hi10)).toBe(false);
    const undo = acceptHigh10();
    expect(MediaSource.isTypeSupported(hi10)).toBe(true);
    new MediaSource().addSourceBuffer(hi10);
    expect(seen.slice(1)).toEqual([high, high]);

    undo();
    expect(MediaSource.isTypeSupported(hi10)).toBe(false);
    new MediaSource().addSourceBuffer(hi10);
    expect(seen.at(-1)).toBe(hi10);
  });

  it("does nothing where there is no MediaSource", () => {
    vi.stubGlobal("MediaSource", undefined);
    expect(() => acceptHigh10()()).not.toThrow();
  });
});

describe("AC-3 converted on the server", () => {
  const ac3: Audio = {
    index: 0,
    codec: "ac-3",
    language: "eng",
    name: "",
    channels: 6,
    sample_rate: 48_000,
    default: true,
    converted_from: null,
  };
  const aac: Audio = { ...ac3, index: 1, codec: "mp4a.40.2", channels: 2, default: false };
  const copy: Audio = { ...ac3, index: 2, codec: "flac", converted_from: 0 };
  const film = (audio: Audio[]) => ready({ audio });
  const lacking =
    (...not: string[]): Supported =>
    async (t) =>
      !not.some((c) => t.includes(c));

  it("plays the copy, says nothing and lists one track, where AC-3 cannot be decoded", async () => {
    const p = await checkPlayability(film([ac3, aac, copy]), lacking("ac-3"));
    expect(p).toMatchObject({ kind: "ok", audio: 2, fellBackFrom: null, missing: [] });
    expect(p.kind === "ok" && p.tracks.map((t) => t.index)).toEqual([2, 1]);
  });

  it("keeps the real thing where the browser decodes it", async () => {
    const p = await checkPlayability(film([ac3, aac, copy]), lacking());
    expect(p).toMatchObject({ kind: "ok", audio: 0, fellBackFrom: null });
    expect(p.kind === "ok" && p.tracks.map((t) => t.index)).toEqual([0, 1]);
  });

  it("still says what is missing where FLAC fails too", async () => {
    const p = await checkPlayability(film([ac3, copy]), lacking("ac-3", "flac"));
    expect(p).toMatchObject({ kind: "ok", audio: null, missing: ["Dolby Digital (AC-3)"] });
  });

  it("does the same for Dolby Digital Plus (E-AC-3)", async () => {
    const eac3: Audio = { ...ac3, codec: "ec-3" };
    const p = await checkPlayability(film([eac3, aac, copy]), lacking("ec-3"));
    expect(p).toMatchObject({ kind: "ok", audio: 2, fellBackFrom: null, missing: [] });
    expect(p.kind === "ok" && p.tracks.map((t) => t.index)).toEqual([2, 1]);
    const real = await checkPlayability(film([eac3, aac, copy]), lacking());
    expect(real).toMatchObject({ kind: "ok", audio: 0 });
    const none = await checkPlayability(film([eac3, copy]), lacking("ec-3", "flac"));
    expect(none).toMatchObject({
      kind: "ok",
      audio: null,
      missing: ["Dolby Digital Plus (E-AC-3)"],
    });
  });

  it("does the same for DTS, which no browser's Media Source accepts", async () => {
    for (const codec of ["dtsc", "dtsh", "dtsl"]) {
      const dts: Audio = { ...ac3, codec };
      // The browser knows none of the DTS names; FLAC it plays.
      const p = await checkPlayability(film([dts, aac, copy]), lacking("dts"));
      expect(p).toMatchObject({ kind: "ok", audio: 2, fellBackFrom: null, missing: [] });
      expect(p.kind === "ok" && p.tracks.map((t) => t.index)).toEqual([2, 1]);
    }
    const dts: Audio = { ...ac3, codec: "dtsc" };
    const none = await checkPlayability(film([dts]), lacking("dts"));
    expect(none).toMatchObject({ kind: "ok", audio: null, missing: ["DTS"] });
  });

  it("names a copy for what it is", () => {
    expect(audioLabel(copy)).toBe("ENG · Converted on the server · 6 channels");
  });
});
