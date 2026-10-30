import { describe, expect, it } from "vitest";
import { audioName, checkPlayability, videoFamily, type Ready, type Supported } from "./codec";

function ready(over: Partial<Ready> = {}): Ready {
  return {
    release_name: "Film.2020.1080p",
    duration_ms: 7_200_000,
    segments: 1500,
    video_codec: "avc1.640028",
    width: 1920,
    height: 1080,
    video_range: "SDR",
    video_converted: false,
    audio: [
      { index: 0, codec: "ac-3", language: "eng", name: "", channels: 6, default: true },
      { index: 1, codec: "mp4a.40.2", language: "deu", name: "", channels: 2, default: false },
    ],
    subtitles: [],
    health: { verdict: "ok", missing: 0, sampled: 20, mbps: 12, bitrate_mbps: 3, slow: false },
    missing_articles: 0,
    unavailable_articles: 0,
    gap_bytes: 0,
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
    expect(videoFamily("vp09.00.10.08").name).toBe("vp09.00.10.08");
  });

  it("names audio codecs", () => {
    expect(audioName("mp4a.40.2")).toBe("AAC");
    expect(audioName("ac-3")).toBe("Dolby Digital (AC-3)");
    expect(audioName("ec-3")).toBe("Dolby Digital Plus (E-AC-3)");
    expect(audioName("opus")).toBe("Opus");
    expect(audioName("weird")).toBe("weird");
  });
});

describe("checkPlayability", () => {
  it("plays the default audio when the browser decodes it", async () => {
    const p = await checkPlayability(ready(), async () => true);
    expect(p).toEqual({ kind: "ok", audio: 0, fellBackFrom: null, missing: [] });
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

  it("falls back to another audio track when the default cannot be decoded", async () => {
    const p = await checkPlayability(ready(), only("avc1.640028,mp4a", 'avc1.640028"'));
    expect(p).toEqual({
      kind: "ok",
      audio: 1,
      fellBackFrom: "Dolby Digital (AC-3)",
      missing: ["Dolby Digital (AC-3)"],
    });
  });

  it("tries the default track first whatever the file order", async () => {
    const r = ready({
      audio: [
        { index: 0, codec: "mp4a.40.2", language: "eng", name: "", channels: 2, default: false },
        { index: 1, codec: "opus", language: "deu", name: "", channels: 2, default: true },
      ],
    });
    const p = await checkPlayability(r, async () => true);
    expect(p).toMatchObject({ audio: 1, fellBackFrom: null });
  });

  it("plays without sound when no track can be decoded, naming them", async () => {
    const p = await checkPlayability(ready(), only('avc1.640028"'));
    expect(p).toEqual({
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
    expect(p).toEqual({ kind: "ok", audio: null, fellBackFrom: null, missing: [] });
  });
});
