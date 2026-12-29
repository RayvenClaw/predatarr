import { describe, expect, it } from "vitest";
import { packingText, STUCK_MS, stepsOf, stuckNote, workText, type Browser } from "./steps";
import { progress } from "./steps.fixture";
import { settled, type StreamInfo } from "./stream";

type Progress = StreamInfo["progress"];

const stream = (phase: string, p: Partial<Progress> = {}): StreamInfo => ({
  id: "s1",
  phase,
  ready: null,
  failure: null,
  library_id: null,
  library_poster: false,
  file_name: null,
  download_stopped: false,
  browsable: false,
  notice: null,
  unlockable: false,
  progress: progress(p),
});

const nothing: Browser = { checked: false, canPlay: false };
const states = (info: StreamInfo, browser = nothing) =>
  stepsOf(info, { browser }).map((s) => `${s.key}:${s.state}`);

const timeline = (...phases: [string, number][]) =>
  phases.map(([phase, at_ms]) => ({ phase, at_ms }));

describe("the steps", () => {
  it("marks the running one and times it to now", () => {
    const steps = stepsOf(
      stream("probing", {
        elapsed_ms: 2_500,
        timeline: timeline(["probing", 400]),
        work: { what: "volumes", done: 3, total: 40 },
      }),
      { browser: nothing },
    );
    expect(steps.map((s) => s.state).slice(0, 2)).toEqual(["now", "next"]);
    expect(steps[0]).toMatchObject({ ms: 2_100, detail: "Reading RAR volume 3 of 40" });
    expect(steps[1]).toMatchObject({ ms: null, detail: null });
  });

  it("times the file picked last, not the first one opened", () => {
    // The timeline only grows: the file list comes back and another file is opened.
    const steps = stepsOf(
      stream("opening", {
        elapsed_ms: 9_000,
        timeline: timeline(
          ["probing", 0],
          ["checking", 100],
          ["opening", 200],
          ["ready", 700],
          ["browse", 5_000],
          ["opening", 8_000],
        ),
      }),
      { browser: nothing },
    );
    expect(steps.find((s) => s.key === "opening")).toMatchObject({ state: "now", ms: 1_000 });
  });

  it("starts with the files on this server", () => {
    const steps = stepsOf(stream("checking"), { browser: nothing });
    expect(steps[0]).toMatchObject({ label: "Looking at the files on this server", state: "done" });
  });

  it("marks the step a failed stream stopped in, keeping the ones behind it", () => {
    const info = stream("failed", {
      timeline: timeline(["probing", 10], ["checking", 20], ["failed", 30]),
      checked: { verdict: "failed", missing: 3, sampled: 20 },
    });
    expect(states(info)).toEqual([
      "probing:done",
      "checking:failed",
      "opening:next",
      "browser:next",
      "segment:next",
      "picture:next",
    ]);
    expect(stepsOf(info, { browser: nothing })[1]?.detail).toBe("20 checked, 3 missing");
  });

  it("walks through the browser's part once the server is ready", () => {
    const ready = (p: Partial<Progress> = {}) => stream("ready", p);
    const tail = (info: StreamInfo, b: Browser) => states(info, b).slice(3);
    expect(tail(ready(), nothing)).toEqual(["browser:now", "segment:next", "picture:next"]);
    const checked = { checked: true, canPlay: false };
    expect(tail(ready(), checked)).toEqual(["browser:done", "segment:now", "picture:next"]);
    const built = ready({ segments_built: 1 });
    expect(tail(built, checked)).toEqual(["browser:done", "segment:done", "picture:now"]);
    expect(tail(built, { checked: true, canPlay: true })).toEqual([
      "browser:done",
      "segment:done",
      "picture:done",
    ]);
    // The picture came between two answers from the server: it still had to have a segment.
    expect(tail(ready(), { checked: true, canPlay: true })).toEqual([
      "browser:done",
      "segment:done",
      "picture:done",
    ]);
  });

  it("says what the first segment is up to", () => {
    const detail = (p: Partial<Progress>) =>
      stepsOf(stream("ready", p), { browser: nothing })[4]?.detail;
    expect(detail({})).toBeNull();
    expect(detail({ segments_building: 1 })).toBe("Building it");
    expect(detail({ segments_building: 1, segments_failed: 2 })).toBe("Building it, 2 failed");
    expect(detail({ segments_failed: 2 })).toBe("2 failed");
    expect(detail({ segments_built: 1, last_build_ms: 800 })).toBe("Built in 800 ms");
  });
});

describe("what a step is doing", () => {
  it.each([
    [{ what: "files", done: 2, total: 9 }, "File 2 of 9"],
    [{ what: "contents", done: 1, total: 4 }, "Looking inside the archive: 1 of 4"],
    [{ what: "articles", done: 16, total: 200 }, "16 of 200 articles checked"],
    [{ what: "password", done: 0, total: 0 }, "Opening the archive"],
    [{ what: "index", done: 0, total: 0 }, "1.0 MB of the file read"],
    // A total of 0 could not be counted.
    [{ what: "files", done: 3, total: 0 }, "File 3"],
    [{ what: "volumes", done: 5, total: 0 }, "Reading RAR volume 5"],
    [{ what: "articles", done: 16, total: 0 }, "16 articles checked"],
  ])("reads %j", (work, text) => {
    expect(workText(progress({ work, bytes_read: 1_048_576 }))).toBe(text);
  });

  it("is nothing without work, and nothing for a kind it does not know", () => {
    expect(workText(progress())).toBeNull();
    expect(workText(progress({ work: { what: "new", done: 0, total: 0 } }))).toBeNull();
  });
});

describe("how a file is posted", () => {
  const file = (over: Partial<NonNullable<Progress["file"]>>) => ({
    container: "ebml",
    packing: "file",
    compressed: false,
    encrypted: false,
    size: 1,
    posted_files: 1,
    ...over,
  });

  it.each([
    [file({}), "plain file"],
    [file({ packing: "split", posted_files: 3 }), "split into 3 pieces"],
    [file({ packing: "rar", posted_files: 1 }), "RAR archive, 1 volume"],
    [
      file({ packing: "7z", posted_files: 2, compressed: true, encrypted: true }),
      "7z archive, 2 volumes, compressed, encrypted",
    ],
    [file({ packing: "zip", posted_files: 1 }), "ZIP archive, 1 volume"],
  ])("%#", (f, text) => {
    expect(packingText(f)).toBe(text);
  });
});

describe("a stuck stream", () => {
  const quiet = (p: Partial<Progress> = {}) => ({ quiet_ms: STUCK_MS, ...p });

  it("says nothing while things move", () => {
    expect(stuckNote(stream("probing", { quiet_ms: STUCK_MS - 1 }), false)).toBeNull();
  });

  it("waits for this server's disk", () => {
    expect(stuckNote(stream("probing", quiet()), false)).toBe(
      "Nothing has moved for 10 s. Waiting for this server's disk.",
    );
  });

  it("watches the first segment, and stops at the first picture or a failure", () => {
    const building = quiet({ segments_building: 1 });
    expect(stuckNote(stream("ready", building), false)).not.toBeNull();
    expect(stuckNote(stream("ready", building), true)).toBeNull();
    expect(stuckNote(stream("ready", quiet()), false)).toBeNull();
    expect(stuckNote(stream("failed", quiet()), false)).toBeNull();
  });
});

describe("settled", () => {
  const p = (segments_building: number, quiet_ms: number) =>
    ({ segments_building, quiet_ms }) as StreamInfo["progress"];

  it("keeps the fast poll while something moves or could still get stuck", () => {
    expect(settled(p(1, STUCK_MS * 10))).toBe(false);
    expect(settled(p(0, STUCK_MS - 1))).toBe(false);
  });

  it("slows down on a page that waits for nothing", () => {
    expect(settled(p(0, STUCK_MS))).toBe(true);
  });
});
