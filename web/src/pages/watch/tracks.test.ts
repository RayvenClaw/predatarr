import { describe, expect, it, vi } from "vitest";
import { keepCues, scriptTrack } from "./tracks";
import { FakeVTTCue, fakeVideo } from "./tracks.fixture";

const cue = (from: number, to: number, text: string) =>
  new FakeVTTCue(from, to, text) as unknown as TextTrackCue;

describe("a text track written by the page", () => {
  it("is made once per kind and name", () => {
    const { video, tracks } = fakeVideo();
    const a = scriptTrack(video, "chapters", "Chapters");
    expect(scriptTrack(video, "chapters", "Chapters")).toBe(a);
    scriptTrack(video, "metadata", "thumbnails");
    expect(tracks.map((t) => t.kind)).toEqual(["chapters", "metadata"]);
  });

  it("gets its cues, readable, and tells the skin", () => {
    const { video, tracks, list } = fakeVideo();
    const changed = vi.fn();
    list.addEventListener("change", changed);
    const stop = keepCues(video, scriptTrack(video, "chapters", "Chapters"), [
      cue(0, 60, "Opening"),
      cue(60, 600, "Part one"),
    ]);
    expect(tracks[0]?.mode).toBe("hidden");
    expect(tracks[0]?.cues.map((c) => c.text)).toEqual(["Opening", "Part one"]);
    expect(changed).toHaveBeenCalledTimes(1);
    stop();
    expect(tracks[0]?.cues).toEqual([]);
    expect(changed).toHaveBeenCalledTimes(2);
  });

  it("writes them again after hls.js emptied the track for a new playlist", () => {
    const { video, tracks, list } = fakeVideo();
    const stop = keepCues(video, scriptTrack(video, "chapters", "Chapters"), [
      cue(0, 60, "Opening"),
      cue(60, 600, "Part one"),
    ]);
    const changed = vi.fn();
    list.addEventListener("change", changed);
    // Nothing lost: nothing written, the skin is not woken.
    video.dispatchEvent(new Event("loadedmetadata"));
    expect(changed).not.toHaveBeenCalled();
    // What hls.js does to every track when it loads a playlist.
    tracks[0]?.cues.splice(0);
    video.dispatchEvent(new Event("loadedmetadata"));
    expect(tracks[0]?.cues.map((c) => c.text)).toEqual(["Opening", "Part one"]);
    expect(changed).toHaveBeenCalledTimes(1);
    // A track switched off has no cues to read: it is switched back.
    if (tracks[0]) tracks[0].mode = "disabled";
    video.dispatchEvent(new Event("durationchange"));
    expect(tracks[0]?.mode).toBe("hidden");
    // Stopped: the element's later sources are left alone.
    stop();
    video.dispatchEvent(new Event("loadstart"));
    expect(tracks[0]?.cues).toEqual([]);
  });
});
