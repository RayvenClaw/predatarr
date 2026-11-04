import { afterEach, describe, expect, it, vi } from "vitest";
import { addTrack, refusal, videoWithin, type SubtitleFile } from "./subtitleFiles";

const file: SubtitleFile = {
  id: null,
  language: "eng",
  name: "English (added)",
  forced: false,
  cues: [
    { start_ms: 1000, end_ms: 2500, text: "Hello <i>there</i>" },
    { start_ms: 3000, end_ms: 4000, text: "a &amp; b" },
  ],
};

class FakeCue {
  constructor(
    public startTime: number,
    public endTime: number,
    public text: string,
  ) {}
}

function fakeVideo(existing: { kind: string; mode: string }[] = []) {
  const added: { kind: string; label: string; language: string; mode: string; cues: FakeCue[] }[] =
    [];
  const video = {
    textTracks: existing,
    addTextTrack: (kind: string, label: string, language: string) => {
      const t = {
        kind,
        label,
        language,
        mode: "hidden",
        cues: [] as FakeCue[],
        addCue(c: FakeCue) {
          this.cues.push(c);
        },
      };
      added.push(t);
      return t;
    },
  };
  return { video: video as unknown as HTMLVideoElement, added, existing };
}

afterEach(() => vi.unstubAllGlobals());

describe("subtitle files", () => {
  it("refuses what the server would", () => {
    expect(refusal({ name: "a.srt", size: 10 })).toBeNull();
    expect(refusal({ name: "A.ASS", size: 10 })).toBeNull();
    expect(refusal({ name: "a.sub", size: 10 })).toMatch(/Only \.srt/);
    expect(refusal({ name: "a.srt", size: 0 })).toMatch(/empty/);
    expect(refusal({ name: "a.srt", size: 2 << 20 })).toMatch(/1 MiB/);
  });

  it("adds the cues as a shown track and switches the others off", () => {
    vi.stubGlobal("VTTCue", FakeCue);
    const { video, added, existing } = fakeVideo([
      { kind: "subtitles", mode: "showing" },
      { kind: "metadata", mode: "hidden" },
    ]);
    addTrack(video, file, true);
    expect(existing[0]?.mode).toBe("disabled");
    expect(existing[1]?.mode).toBe("hidden");
    expect(added).toHaveLength(1);
    expect(added[0]).toMatchObject({
      kind: "subtitles",
      label: "English (added)",
      language: "eng",
      mode: "showing",
    });
    expect(added[0]?.cues.map((c) => [c.startTime, c.endTime, c.text])).toEqual([
      [1, 2.5, "Hello <i>there</i>"],
      [3, 4, "a &amp; b"],
    ]);
  });

  it("keeps a saved file switched off and leaves an unknown language empty", () => {
    vi.stubGlobal("VTTCue", FakeCue);
    const { video, added, existing } = fakeVideo([{ kind: "subtitles", mode: "showing" }]);
    addTrack(video, { ...file, language: "und" }, false);
    expect(existing[0]?.mode).toBe("showing");
    expect(added[0]).toMatchObject({ language: "", mode: "disabled" });
  });

  it("finds the video next to an element", () => {
    const root = document.createElement("div");
    const video = document.createElement("video");
    const menus = document.createElement("div");
    const me = document.createElement("b");
    menus.append(me);
    root.append(video, menus);
    expect(videoWithin(me)).toBe(video);
    expect(videoWithin(null)).toBeNull();
  });
});
